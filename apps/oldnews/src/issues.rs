//! The issues this application can open, and where each one is kept.
//!
//! The Library of Congress files scanned newspapers by the batch they were
//! sent in, so an address cannot be worked out from a title and a date alone.
//! The list of batches, papers and dates is therefore carried with the
//! application (`tools/make_index.py` makes it). It holds no pictures and no
//! text: those are fetched when a page is opened.

use crate::calendar::{Day, MonthDay};
use crate::region::Region;

const PAPERS: &str = include_str!("data/papers.txt");
const ISSUES: &str = include_str!("data/issues.txt");
const STORAGE: &str = "https://tile.loc.gov/storage-services/service/ndnp";
const PICTURES: &str = "https://tile.loc.gov/image-services/iiif/service:ndnp";

/// How far back the application looks when it chooses a page for today.
const YEARS_AGO: i32 = 100;
/// How many years either side of that still count as about a hundred.
const AROUND: i32 = 10;

/// One day's paper.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Issue {
    batch: String,
    paper: String,
    reel: String,
    pub day: Day,
}

/// The name of one paper and the town it was printed in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Paper {
    pub title: &'static str,
    pub place: &'static str,
}

impl Issue {
    /// Reads an issue back from saved text. Anything that could not be part of
    /// an address is refused, so a damaged record cannot ask for one.
    pub fn from_words(batch: &str, paper: &str, reel: &str, day: &str) -> Option<Self> {
        let plain = |text: &str| {
            !text.is_empty()
                && text.len() <= 40
                && text
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        };
        if !plain(batch) || !plain(reel) || paper_named(paper).is_none() {
            return None;
        }
        Some(Self {
            batch: batch.to_owned(),
            paper: paper.to_owned(),
            reel: reel.to_owned(),
            day: Day::from_digits(day)?,
        })
    }

    /// The issue as saved text, which [`Self::from_words`] reads.
    pub fn words(&self) -> String {
        format!(
            "{} {} {} {}",
            self.batch,
            self.paper,
            self.reel,
            self.day.digits()
        )
    }

    pub fn paper(&self) -> Paper {
        paper_named(&self.paper).unwrap_or(Paper {
            title: "Newspaper",
            place: "",
        })
    }

    fn owner(&self) -> &str {
        self.batch.split('_').next().unwrap_or_default()
    }

    fn folder(&self) -> String {
        format!(
            "{STORAGE}/{}/batch_{}/data/{}/{}/{}01",
            self.owner(),
            self.batch,
            self.paper,
            self.reel,
            self.day.digits()
        )
    }

    /// The file that lists the pages of this issue.
    pub fn contents_address(&self) -> String {
        format!("{}/{}01.xml", self.folder(), self.day.digits())
    }

    /// The words a computer read from one page, with their places on it.
    pub fn words_address(&self, page: &str) -> String {
        format!("{}/{page}.xml", self.folder())
    }

    /// A picture of a page, or of part of one, `width` pixels across.
    pub fn picture_address(&self, page: &str, part: Option<Region>, width: u32) -> String {
        let region = part.map_or_else(|| "full".to_owned(), Region::percent);
        format!(
            "{PICTURES}:{}:batch_{}:data:{}:{}:{}01:{page}/{region}/{width},/0/default.jpg",
            self.owner(),
            self.batch,
            self.paper,
            self.reel,
            self.day.digits()
        )
    }
}

fn paper_named(id: &str) -> Option<Paper> {
    PAPERS.lines().find_map(|line| {
        let mut parts = line.split('|');
        (parts.next()? == id).then_some(())?;
        Some(Paper {
            title: parts.next()?,
            place: parts.next()?,
        })
    })
}

/// Calls `found` with each issue's paper line and day.
fn each_issue(mut found: impl FnMut([&'static str; 3], Day)) {
    for line in ISSUES.lines() {
        let mut parts = line.split(' ');
        let (Some(batch), Some(paper), Some(reel), Some(first)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let Some(mut day) = Day::from_digits(first) else {
            continue;
        };
        found([batch, paper, reel], day);
        for gap in parts {
            let (step, times) = gap.split_once('*').unwrap_or((gap, "1"));
            let (Ok(step), Ok(times)) = (step.parse::<i32>(), times.parse::<u32>()) else {
                break;
            };
            for _ in 0..times {
                day = Day(day.0 + step);
                found([batch, paper, reel], day);
            }
        }
    }
}

/// Every issue printed on this day of the year, the newest first.
pub fn printed_on(wanted: MonthDay) -> Vec<Issue> {
    let mut issues = Vec::new();
    each_issue(|[batch, paper, reel], day| {
        let (_, month, of_month) = day.date();
        if month == wanted.month && of_month == wanted.day {
            issues.push(Issue {
                batch: batch.to_owned(),
                paper: paper.to_owned(),
                reel: reel.to_owned(),
                day,
            });
        }
    });
    issues.sort_by(|a, b| {
        b.day
            .cmp(&a.day)
            .then_with(|| a.paper().title.cmp(b.paper().title))
    });
    issues
}

/// The issue to open on `today`: one from exactly a hundred years ago when the
/// list has it, and otherwise one from the years around it.
///
/// Taking the nearest one every time would open the same two country weeklies
/// for most of a year, because they are the ones that ran on into the late
/// 1920s. So the papers of those years take turns, by the day.
pub fn for_today(issues: &[Issue], today: Day) -> Option<&Issue> {
    let wanted = today.date().0 - YEARS_AGO;
    let apart = |issue: &Issue| (issue.day.date().0 - wanted).abs();
    let nearest = issues.iter().map(apart).min()?;
    // Whatever the year, there is always the nearest one to open.
    let reach = if nearest == 0 { 0 } else { nearest.max(AROUND) };
    let near: Vec<&Issue> = issues
        .iter()
        .filter(|issue| apart(issue) <= reach)
        // The one Spanish paper is in the lists for whoever wants it, and is
        // not put in front of an owner who may not read it.
        .filter(|issue| !issue.paper().title.ends_with("in Spanish"))
        .collect();
    let turn = usize::try_from(today.0.unsigned_abs()).ok()? % near.len().max(1);
    near.get(turn).copied()
}

/// How many issues, how many papers, and the first and last year of them.
pub fn extent() -> (usize, usize, i32, i32) {
    let (mut count, mut first, mut last) = (0, i32::MAX, i32::MIN);
    each_issue(|_, day| {
        count += 1;
        first = first.min(day.0);
        last = last.max(day.0);
    });
    (
        count,
        PAPERS.lines().count(),
        Day(first).date().0,
        Day(last).date().0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_day_of_the_year_has_papers_and_the_leap_day_does_too() {
        let mut day = MonthDay { month: 1, day: 1 };
        for _ in 0..366 {
            let issues = printed_on(day);
            assert!(issues.len() >= 10, "{} has {}", day.words(), issues.len());
            assert!(for_today(&issues, Day(20_000)).is_some());
            day = day.stepped(true);
        }
        assert_eq!(day, MonthDay { month: 1, day: 1 });
    }

    #[test]
    fn todays_paper_is_about_a_hundred_years_old_and_changes_with_the_day() {
        let mut titles = std::collections::BTreeSet::new();
        for day in 0..60 {
            let today = Day(Day::new(2026, 12, 1).unwrap().0 + day);
            let (year, month, of_month) = today.date();
            let issues = printed_on(MonthDay::new(month, of_month).unwrap());
            let issue = for_today(&issues, today).unwrap();
            assert!((issue.day.date().0 - (year - 100)).abs() <= 10);
            titles.insert(issue.paper().title);
        }
        assert!(titles.len() >= 5, "{titles:?}");
        assert_eq!(for_today(&[], Day(0)), None);
    }

    #[test]
    fn nothing_printed_after_1930_is_offered() {
        let (count, papers, first, last) = extent();
        assert_eq!((count, papers), (28_708, 54));
        assert!(first < 1800 && last == 1930, "{first} to {last}");
    }

    #[test]
    fn the_papers_of_a_day_are_listed_newest_first() {
        let issues = printed_on(MonthDay { month: 12, day: 10 });
        assert!(issues.windows(2).all(|pair| pair[0].day >= pair[1].day));
        // Two of the papers were printed on this same day.
        assert!(issues.iter().any(|issue| {
            issue.day.digits() == "19191210" && issue.paper().title == "The Topeka State Journal"
        }));
    }

    #[test]
    fn an_issue_knows_its_addresses_and_survives_being_saved() {
        let issue =
            Issue::from_words("khi_bender_ver01", "sn82016014", "00295870060", "19180703").unwrap();
        assert_eq!(
            issue.contents_address(),
            "https://tile.loc.gov/storage-services/service/ndnp/khi/batch_khi_bender_ver01/data/\
             sn82016014/00295870060/1918070301/1918070301.xml"
        );
        let part = Region {
            left: 2500,
            top: 0,
            width: 3333,
            height: 3105,
        };
        assert_eq!(
            issue.picture_address("0018", Some(part), 1072),
            "https://tile.loc.gov/image-services/iiif/service:ndnp:khi:batch_khi_bender_ver01:data:\
             sn82016014:00295870060:1918070301:0018/pct:25.00,0.00,33.33,31.05/1072,/0/default.jpg"
        );
        let words = issue.words();
        let mut parts = words.split(' ');
        let mut next = || parts.next().unwrap();
        assert_eq!(
            Issue::from_words(next(), next(), next(), next()),
            Some(issue)
        );
    }

    #[test]
    fn a_damaged_record_cannot_make_an_address() {
        assert!(Issue::from_words("../x", "sn82016014", "1", "19180703").is_none());
        assert!(Issue::from_words("khi_bender_ver01", "sn1", "1", "19180703").is_none());
        assert!(Issue::from_words("khi_bender_ver01", "sn82016014", "1", "19180732").is_none());
    }
}
