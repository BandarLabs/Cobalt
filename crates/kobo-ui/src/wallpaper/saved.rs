//! What an application leaves for the sleeping reader to show.
//!
//! No application runs while the reader sleeps, so a page made of an
//! application's own content has to be written down beforehand. The record is
//! plain text with one field to a line and a date on every entry, which is
//! what lets a page turn at midnight for a month with nobody opening the
//! application. It carries words and positions, never a layout: every page is
//! set by the runtime, in [`super::pages`].
//!
//! Applications are updated apart from the runtime, so the record is read as
//! something a stranger wrote. A version or a kind this runtime does not know,
//! a stray control character or a missing field refuses the whole record, and
//! the caller then shows the moon calendar. A field it does not know inside an
//! entry is passed over, so a newer application can say more to a newer
//! runtime without losing its page on this one.
use super::{DeskData, SleepMoment, SleepScene};

/// The most a record may hold. A month of long openings fits.
const LONGEST: usize = 64 * 1024;
/// A month of entries, one to a day.
const MOST_ENTRIES: usize = 31;
/// The longest single field: an opening paragraph, with room to spare.
const LONGEST_FIELD: usize = 4096;
/// More lines than any poem that fits a page has.
const MOST_LINES: usize = 80;
/// The titles under a lead article.
const MOST_OTHERS: usize = 6;

/// One whole poem. An empty line is the space between two stanzas.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Poem {
    pub title: String,
    pub poet: String,
    /// The book and its year, or empty when the application does not say.
    pub source: String,
    pub lines: Vec<String>,
}

/// One saved article, with as much of its opening as was saved with it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Article {
    pub title: String,
    pub site: String,
    /// Zero when the source does not say.
    pub minutes: u32,
    pub paragraphs: Vec<String>,
}

/// One position to solve and the answer to the one before it.
#[derive(Clone, Debug, PartialEq)]
pub struct Chess {
    /// Where the position came from.
    pub title: String,
    /// From the eighth rank down and the a file across, in FEN's letters.
    pub board: [[Option<char>; 8]; 8],
    pub black_to_move: bool,
    /// The answer to the position shown the day before. Today's answer is
    /// read from the record and dropped here, so nothing that draws the page
    /// is ever holding it.
    pub yesterday: Option<String>,
}

/// The day's page, picked out of a record and checked.
#[derive(Clone, Debug, PartialEq)]
pub enum SavedPage {
    Poem(Poem),
    /// The lead article, then the ones that follow it in the owner's list.
    FrontPage(Article, Vec<Article>),
    Chess(Box<Chess>),
}

impl SleepScene {
    /// The key an application keeps its record under, and the record's first
    /// line. The number is the version of the whole format.
    pub const PAGE_KEY: &'static str = "sleep-page-v1";

    /// The application whose record a scene is drawn from, for the scenes
    /// that are drawn from one.
    #[must_use]
    pub const fn page_app(self) -> Option<&'static str> {
        match self {
            Self::Poem => Some("verses"),
            Self::FrontPage => Some("readlater"),
            Self::Chess => Some("lichess"),
            _ => None,
        }
    }
}

impl DeskData {
    /// Reads the page for `now` out of an application's record. Says whether
    /// there was one, and leaves no page behind when there was not.
    pub fn take_page(&mut self, scene: SleepScene, record: &str, now: SleepMoment) -> bool {
        self.page = page(scene, record, now.day_number());
        self.page.is_some()
    }

    /// Whether the page read is the one `scene` shows.
    pub(super) fn has_page(&self, scene: SleepScene) -> bool {
        matches!(
            (scene, &self.page),
            (SleepScene::Poem, Some(SavedPage::Poem(_)))
                | (SleepScene::FrontPage, Some(SavedPage::FrontPage(..)))
                | (SleepScene::Chess, Some(SavedPage::Chess(_)))
        )
    }
}

/// One dated entry and its fields, in the order they were written.
struct Entry<'a> {
    day: i64,
    fields: Vec<(&'a str, &'a str)>,
}

impl<'a> Entry<'a> {
    fn all<'b>(&'b self, name: &'b str) -> impl Iterator<Item = &'a str> + 'b {
        self.fields
            .iter()
            .filter(move |(field, _)| *field == name)
            .map(|(_, value)| *value)
    }

    fn text(&self, name: &str) -> String {
        self.all(name).next().unwrap_or_default().trim().to_owned()
    }

    fn title(&self) -> Option<String> {
        Some(self.text("title")).filter(|title| !title.is_empty())
    }
}

fn page(scene: SleepScene, record: &str, today: i64) -> Option<SavedPage> {
    scene.page_app()?;
    let entries = entries(record, scene.name(), today)?;
    let shown = place(&entries, today);
    match scene {
        SleepScene::Poem => poem(&entries[shown]).map(SavedPage::Poem),
        SleepScene::FrontPage => {
            let lead = article(&entries[shown])?;
            // The rest of the page is the rest of the list, from the next
            // article on, so tomorrow's lead is first under today's.
            let others = (1..entries.len().min(MOST_OTHERS + 1))
                .filter_map(|after| article(&entries[(shown + after) % entries.len()]))
                .collect();
            Some(SavedPage::FrontPage(lead, others))
        }
        SleepScene::Chess => {
            let mut chess = position(&entries[shown])?;
            // Only when a different position was up yesterday. On the first
            // day of a record, or with a single position in it, the answer
            // there is to print is the one to the board on the page.
            let before = place(&entries, today - 1);
            if before != shown && entries[0].day < today {
                chess.yesterday =
                    Some(entries[before].text("answer")).filter(|answer| !answer.is_empty());
            }
            Some(SavedPage::Chess(Box::new(chess)))
        }
        _ => None,
    }
}

/// The entry for `today`. Poems, positions and saved articles do not go
/// false, so a record that has run out starts again from the beginning.
fn place(entries: &[Entry<'_>], today: i64) -> usize {
    entries
        .iter()
        .position(|entry| entry.day == today)
        .unwrap_or_else(|| {
            let count = i64::try_from(entries.len()).unwrap_or(1).max(1);
            let since = today.saturating_sub(entries[0].day).rem_euclid(count);
            usize::try_from(since).unwrap_or(0)
        })
}

/// The entries of a record of this version and kind that is still good
/// `today`, in the order of their dates. Never empty.
fn entries<'a>(record: &'a str, kind: &str, today: i64) -> Option<Vec<Entry<'a>>> {
    if record.len() > LONGEST {
        return None;
    }
    let mut lines = record.split_terminator('\n');
    if lines.next()? != SleepScene::PAGE_KEY || lines.next()?.strip_prefix("kind\t")? != kind {
        return None;
    }
    let mut entries: Vec<Entry<'a>> = Vec::new();
    for line in lines {
        let (field, value) = line.split_once('\t')?;
        if value.len() > LONGEST_FIELD || value.chars().any(char::is_control) {
            return None;
        }
        match (field, entries.last_mut()) {
            ("day", _) => entries.push(Entry {
                day: value.parse().ok()?,
                fields: Vec::new(),
            }),
            // Only a list or a plan goes false, and its application says when.
            ("until", None) => {
                if value.parse::<i64>().ok()? < today {
                    return None;
                }
            }
            (_, None) => {}
            (_, Some(entry)) => entry.fields.push((field, value)),
        }
    }
    entries.sort_by_key(|entry| entry.day);
    let repeated = entries.windows(2).any(|pair| pair[0].day == pair[1].day);
    (!entries.is_empty() && entries.len() <= MOST_ENTRIES && !repeated).then_some(entries)
}

fn poem(entry: &Entry<'_>) -> Option<Poem> {
    let lines: Vec<String> = entry
        .all("line")
        .map(|line| line.trim_end().to_owned())
        .collect();
    let written = lines.first().is_some_and(|line| !line.is_empty()) && lines.len() <= MOST_LINES;
    written.then_some(Poem {
        title: entry.title()?,
        poet: entry.text("by"),
        source: entry.text("source"),
        lines,
    })
}

fn article(entry: &Entry<'_>) -> Option<Article> {
    Some(Article {
        title: entry.title()?,
        site: entry.text("by"),
        minutes: entry.text("minutes").parse().unwrap_or(0),
        paragraphs: entry
            .all("text")
            .filter(|text| !text.trim().is_empty())
            .map(str::to_owned)
            .collect(),
    })
}

fn position(entry: &Entry<'_>) -> Option<Chess> {
    let fen = entry.text("fen");
    let mut fields = fen.split(' ');
    let mut board = [[None; 8]; 8];
    let mut ranks = fields.next()?.split('/');
    for row in &mut board {
        let mut file = 0;
        for letter in ranks.next()?.chars() {
            match letter {
                '1'..='8' => file += letter.to_digit(10)? as usize,
                'k' | 'q' | 'r' | 'b' | 'n' | 'p' | 'K' | 'Q' | 'R' | 'B' | 'N' | 'P' => {
                    *row.get_mut(file)? = Some(letter);
                    file += 1;
                }
                _ => return None,
            }
        }
        if file != 8 {
            return None;
        }
    }
    let black_to_move = match fields.next()? {
        "w" => false,
        "b" => true,
        _ => return None,
    };
    // A board without one king of each side is a damaged one, and nobody can
    // solve it.
    let kings = |king| {
        board
            .iter()
            .flatten()
            .filter(|man| **man == Some(king))
            .count()
    };
    (ranks.next().is_none() && kings('k') == 1 && kings('K') == 1).then_some(Chess {
        title: entry.title()?,
        board,
        black_to_move,
        yesterday: None,
    })
}

/// Sample pages for the picker and the preview command. Each is a real page:
/// a poem and essays long out of copyright, and two puzzles from Lichess,
/// which gives its puzzles away under CC0.
pub(super) fn sample(scene: SleepScene) -> Option<SavedPage> {
    let essay = |title: &str, site: &str, minutes| Article {
        title: title.into(),
        site: site.into(),
        minutes,
        paragraphs: Vec::new(),
    };
    match scene {
        SleepScene::Poem => Some(SavedPage::Poem(Poem {
            title: "In Time of “The Breaking of Nations”".into(),
            poet: "Thomas Hardy".into(),
            source: "Moments of Vision, 1917".into(),
            lines: [
                "Only a man harrowing clods",
                "In a slow silent walk",
                "With an old horse that stumbles and nods",
                "Half asleep as they stalk.",
                "",
                "Only thin smoke without flame",
                "From the heaps of couch-grass;",
                "Yet this will go onward the same",
                "Though Dynasties pass.",
                "",
                "Yonder a maid and her wight",
                "Come whispering by:",
                "War’s annals will cloud into night",
                "Ere their story die.",
            ]
            .map(String::from)
            .to_vec(),
        })),
        SleepScene::FrontPage => {
            let mut lead = essay("Walking", "theatlantic.com", 61);
            lead.paragraphs = [
                concat!(
                    "I wish to speak a word for Nature, for absolute Freedom and Wildness, as ",
                    "contrasted with a freedom and culture merely civil,—to regard man as an ",
                    "inhabitant, or a part and parcel of Nature, rather than a member of ",
                    "society. I wish to make an extreme statement, if so I may make an ",
                    "emphatic one, for there are enough champions of civilization: the ",
                    "minister and the school committee and every one of you will take care of ",
                    "that."
                ),
                concat!(
                    "I have met with but one or two persons in the course of my life who ",
                    "understood the art of Walking, that is, of taking walks—who had a ",
                    "genius, so to speak, for sauntering, which word is beautifully derived ",
                    "“from idle people who roved about the country, in the Middle Ages, and ",
                    "asked charity, under pretense of going à la Sainte Terre,” to the Holy ",
                    "Land, till the children exclaimed, “There goes a Sainte-Terrer,” a ",
                    "Saunterer, a Holy-Lander. They who never go to the Holy Land in their ",
                    "walks, as they pretend, are indeed mere idlers and vagabonds; but they ",
                    "who do go there are saunterers in the good sense, such as I mean. Some, ",
                    "however, would derive the word from sans terre without land or a home, ",
                    "which, therefore, in the good sense, will mean, having no particular ",
                    "home, but equally at home everywhere. For this is the secret of ",
                    "successful sauntering. He who sits still in a house all the time may be ",
                    "the greatest vagrant of all; but the saunterer, in the good sense, is no ",
                    "more vagrant than the meandering river, which is all the while ",
                    "sedulously seeking the shortest course to the sea. But I prefer the ",
                    "first, which, indeed, is the most probable derivation. For every walk is ",
                    "a sort of crusade, preached by some Peter the Hermit in us, to go forth ",
                    "and reconquer this Holy Land from the hands of the Infidels."
                ),
                concat!(
                    "It is true, we are but faint-hearted crusaders, even the walkers, ",
                    "nowadays, who undertake no persevering, never-ending enterprises. Our ",
                    "expeditions are but tours, and come round again at evening to the old ",
                    "hearth-side from which we set out. Half the walk is but retracing our ",
                    "steps. We should go forth on the shortest walk, perchance, in the spirit ",
                    "of undying adventure, never to return,—prepared to send back our ",
                    "embalmed hearts only as relics to our desolate kingdoms. If you are ",
                    "ready to leave father and mother, and brother and sister, and wife and ",
                    "child and friends, and never see them again,—if you have paid your ",
                    "debts, and made your will, and settled all your affairs, and are a free ",
                    "man; then you are ready for a walk."
                ),
            ]
            .map(String::from)
            .to_vec();
            Some(SavedPage::FrontPage(
                lead,
                vec![
                    essay("On Running After One’s Hat", "gutenberg.org", 7),
                    essay("The Worship of the Wealthy", "gutenberg.org", 7),
                    essay("The Case for the Ephemeral", "gutenberg.org", 9),
                ],
            ))
        }
        SleepScene::Chess => {
            let mut chess = position(&Entry {
                day: 0,
                fields: vec![
                    ("title", "Lichess puzzle uy83z"),
                    ("fen", "6k1/6b1/pp4R1/3Pp2p/1P2N2q/P2QBK2/7r/4R3 b - - 0 1"),
                ],
            })?;
            // The answer to Lichess puzzle 00sHx.
            chess.yesterday = Some("1. Be6+ Kd8 2. Qf8#".into());
            Some(SavedPage::Chess(Box::new(chess)))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BACK_RANK: &str = "2r3k1/5ppp/8/8/8/8/4RPPP/4R1K1 w - - 0 1";

    fn poems(days: std::ops::Range<i64>) -> String {
        days.fold(
            "sleep-page-v1\nkind\tpoem\n".to_owned(),
            |record, day| {
                format!("{record}day\t{day}\ntitle\tNumber {day}\nby\tA poet\nline\tOne\nline\t\nline\tTwo\n")
            },
        )
    }

    fn title(record: &str, today: i64) -> Option<String> {
        match page(SleepScene::Poem, record, today)? {
            SavedPage::Poem(poem) => Some(poem.title),
            _ => None,
        }
    }

    #[test]
    fn a_page_turns_with_the_date_and_goes_round_again_when_the_month_is_up() {
        let record = poems(100..131);
        assert_eq!(title(&record, 100).as_deref(), Some("Number 100"));
        assert_eq!(title(&record, 130).as_deref(), Some("Number 130"));
        assert_eq!(title(&record, 131).as_deref(), Some("Number 100"));
        assert_eq!(title(&record, 133).as_deref(), Some("Number 102"));
        // A clock set back still gets a page.
        assert_eq!(title(&record, 99).as_deref(), Some("Number 130"));
    }

    #[test]
    fn a_blank_line_of_a_poem_is_kept_as_the_space_between_stanzas() {
        let Some(SavedPage::Poem(poem)) = page(SleepScene::Poem, &poems(5..6), 5) else {
            panic!("no poem");
        };
        assert_eq!(poem.lines, ["One", "", "Two"]);
        assert_eq!(poem.poet, "A poet");
        assert!(poem.source.is_empty());
    }

    #[test]
    fn a_damaged_or_foreign_record_is_refused_whole() {
        let good = poems(1..3);
        assert!(title(&good, 1).is_some());
        for bad in [
            String::new(),
            good.replace("sleep-page-v1", "sleep-page-v2"),
            good.replace("kind\tpoem", "kind\tcrossword"),
            good.replace("day\t2", "day\ttwo"),
            good.replace("day\t2", "day\t1"),
            good.replace("Two", "T\u{7}wo"),
            good.replace("by\tA poet", "by A poet"),
            good.replace("Two", &"x".repeat(LONGEST_FIELD + 1)),
            "sleep-page-v1\nkind\tpoem\n".to_owned(),
            poems(0..32),
            format!("{good}{}", "note\tx\n".repeat(LONGEST / 7)),
        ] {
            assert!(title(&bad, 1).is_none(), "{}", &bad[..bad.len().min(60)]);
        }
        // Another scene never reads this one's record.
        assert!(page(SleepScene::Chess, &good, 1).is_none());
        assert!(page(SleepScene::Reading, &good, 1).is_none());
    }

    #[test]
    fn an_entry_without_a_title_or_a_line_shows_nothing_rather_than_half_a_page() {
        let good = poems(1..2);
        assert!(title(&good.replace("title\tNumber 1", "title\t"), 1).is_none());
        assert!(title(&good.replace("line\t", "note\t"), 1).is_none());
        // A field from a newer application is passed over.
        assert!(title(&format!("{good}mood\tcalm\n"), 1).is_some());
    }

    #[test]
    fn content_that_goes_false_is_not_shown_after_the_day_it_names() {
        let dated = poems(1..3).replace("day\t1", "until\t2\nday\t1");
        assert!(title(&dated, 2).is_some());
        assert!(title(&dated, 3).is_none());
    }

    fn puzzles(days: &[i64]) -> String {
        days.iter().fold(
            "sleep-page-v1\nkind\tchess\n".to_owned(),
            |record, day| {
                format!("{record}day\t{day}\ntitle\tPuzzle {day}\nfen\t{BACK_RANK}\nanswer\tAnswer {day}\n")
            },
        )
    }

    fn chess(record: &str, today: i64) -> Option<Chess> {
        match page(SleepScene::Chess, record, today)? {
            SavedPage::Chess(chess) => Some(*chess),
            _ => None,
        }
    }

    #[test]
    fn a_chess_page_carries_the_answer_of_the_day_before_and_never_its_own() {
        let record = puzzles(&[10, 11, 12]);
        assert_eq!(chess(&record, 10).unwrap().yesterday, None);
        for today in 11..40 {
            let shown = chess(&record, today).unwrap();
            let answer = shown.yesterday.clone().unwrap();
            assert_ne!(
                answer.trim_start_matches("Answer"),
                shown.title.trim_start_matches("Puzzle"),
            );
            // The answer is to the board that was up the day before.
            let before = chess(&record, today - 1).unwrap().title;
            assert_eq!(answer.replace("Answer", "Puzzle"), before);
        }
        // With one position there is no other answer to give.
        let single = puzzles(&[10]);
        assert_eq!(chess(&single, 11).unwrap().yesterday, None);
    }

    #[test]
    fn a_board_is_read_from_the_eighth_rank_down_and_a_broken_one_is_refused() {
        let shown = chess(&puzzles(&[1]), 1).unwrap();
        assert!(!shown.black_to_move);
        assert_eq!(shown.board[0][2], Some('r'));
        assert_eq!(shown.board[7][6], Some('K'));
        for bad in [
            "2r3k1/5ppp/8/8/8/8/4RPPP w - - 0 1",
            "2r3k1/5ppp/8/8/8/8/4RPPP/4R1K1/8 w - - 0 1",
            "2r3k1/5pppp/8/8/8/8/4RPPP/4R1K1 w - - 0 1",
            "2r3k1/5pp/8/8/8/8/4RPPP/4R1K1 w - - 0 1",
            "2r3x1/5ppp/8/8/8/8/4RPPP/4R1K1 w - - 0 1",
            "2r5/5ppp/8/8/8/8/4RPPP/4R1K1 w - - 0 1",
            "2r3k1/5ppp/8/8/8/8/4RPPP/4R1K1",
            "",
        ] {
            let record = puzzles(&[1]).replace(BACK_RANK, bad);
            assert!(chess(&record, 1).is_none(), "{bad}");
        }
    }

    #[test]
    fn a_front_page_leads_with_the_days_article_and_lists_the_next_ones() {
        let record = (1..=9).fold(
            "sleep-page-v1\nkind\tfront-page\n".to_owned(),
            |record, day| {
                format!(
                    "{record}day\t{day}\ntitle\tArticle {day}\nby\texample.org\nminutes\t{day}\n"
                )
            },
        );
        let Some(SavedPage::FrontPage(lead, others)) = page(SleepScene::FrontPage, &record, 8)
        else {
            panic!("no front page");
        };
        assert_eq!((lead.title.as_str(), lead.minutes), ("Article 8", 8));
        let titles: Vec<_> = others.iter().map(|other| other.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Article 9",
                "Article 1",
                "Article 2",
                "Article 3",
                "Article 4",
                "Article 5"
            ]
        );
        // One saved article is a page by itself and is not listed under itself.
        let single = "sleep-page-v1\nkind\tfront-page\nday\t1\ntitle\tOnly\nby\texample.org\n";
        let Some(SavedPage::FrontPage(lead, others)) = page(SleepScene::FrontPage, single, 5)
        else {
            panic!("no front page");
        };
        assert_eq!((lead.title.as_str(), lead.minutes), ("Only", 0));
        assert!(others.is_empty());
    }
}
