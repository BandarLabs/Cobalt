//! The saved articles left for the reader to show while it sleeps.
//!
//! When the owner has picked the front page as their sleep screen, the
//! runtime sets one from this record with Read Later closed and Wi-Fi off.
//! Only what is on the reader already goes into it: a title is there after a
//! sync, and the text of an article once it has been opened. Nothing is
//! downloaded for the sleep screen's sake.
use crate::wallabag::Entry;
use kobo_sdk::sleep_page::{SleepEntry, SleepPage, MOST_ENTRIES};
use kobo_sdk::SleepScene;

/// About what the two columns under a headline hold in the smallest type
/// they are set in.
const OPENING: usize = 1800;

/// A front page a day from `today` on, out of the articles still unread.
///
/// The lead moves one article on each day. It is counted from the date and
/// not from the top of the list, or a reader opened every morning would lead
/// with the same article until it was read.
pub fn page(entries: &[Entry], today: i64) -> SleepPage {
    let unread: Vec<&Entry> = entries
        .iter()
        .filter(|entry| !entry.archived && !matches!(entry.title.trim(), "" | "Untitled"))
        .collect();
    let mut page = SleepPage::new(SleepScene::FrontPage);
    let Ok(count) = i64::try_from(unread.len()) else {
        return page;
    };
    for day in (today..).take(unread.len().min(MOST_ENTRIES)) {
        let entry = unread[usize::try_from(day.rem_euclid(count)).unwrap_or(0)];
        page.add(
            day,
            SleepEntry::article(
                &entry.title,
                &entry.site,
                entry.reading_time,
                opening(entry),
            ),
        );
    }
    page
}

/// The first paragraphs of the article, without its title where the page it
/// came from repeats it at the top.
fn opening(entry: &Entry) -> Vec<&str> {
    let mut taken = 0;
    entry
        .content
        .split("\n\n")
        .map(str::trim)
        .filter(|paragraph| !paragraph.is_empty() && *paragraph != entry.title.trim())
        .take_while(|paragraph| {
            let wanted = taken < OPENING;
            taken += paragraph.chars().count();
            wanted
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_sdk::{DeskData, SleepMoment};

    fn article(id: u64) -> Entry {
        Entry {
            id,
            title: format!("Article {id}"),
            site: "example.org".into(),
            reading_time: id,
            content: String::new(),
            position: 0,
            starred: false,
            archived: false,
        }
    }

    fn record(page: &SleepPage) -> String {
        String::from_utf8(page.encode().unwrap()).unwrap()
    }

    #[test]
    fn the_lead_moves_on_each_day_even_when_the_app_is_opened_every_day() {
        let entries: Vec<Entry> = (1..=5).map(article).collect();
        for today in 20_812..20_830 {
            // Opened today, or last opened yesterday: the same lead.
            let fresh = page(&entries, today);
            assert_eq!(fresh.on(today), page(&entries, today - 1).on(today));
            assert_ne!(fresh.on(today), fresh.on(today + 1));
        }
    }

    #[test]
    fn archived_and_untitled_articles_are_left_out() {
        let mut entries: Vec<Entry> = (1..=3).map(article).collect();
        entries[0].archived = true;
        entries[1].title = "Untitled".into();
        let record = record(&page(&entries, 20_812));
        assert!(record.contains("Article 3"));
        assert!(!record.contains("Article 1") && !record.contains("Untitled"));
        entries[2].archived = true;
        assert!(page(&entries, 20_812).encode().is_none());
        assert!(page(&[], 20_812).encode().is_none());
    }

    #[test]
    fn an_opened_article_brings_its_first_paragraphs_and_not_its_title_twice() {
        let mut entry = article(1);
        entry.content = format!(
            "Article 1\n\nIt began\nin the rain.\n\n{}\n\nToo far down.",
            "Word. ".repeat(400)
        );
        let record = record(&page(&[entry], 20_812));
        assert!(record.contains("title\tArticle 1\n"));
        assert!(!record.contains("text\tArticle 1"));
        assert!(record.contains("text\tIt began in the rain.\n"));
        assert!(!record.contains("Too far down"));
    }

    #[test]
    fn a_long_list_of_long_articles_is_still_one_the_runtime_reads() {
        let entries: Vec<Entry> = (1..=100)
            .map(|id| Entry {
                content: "Подробности в тексте. ".repeat(500),
                ..article(id)
            })
            .collect();
        let record = record(&page(&entries, 20_812));
        for day in [20_812, 20_825, 20_900] {
            assert!(DeskData::default().take_page(
                SleepScene::FrontPage,
                &record,
                SleepMoment {
                    unix: day * 86_400,
                    offset_minutes: 0,
                    time_format: kobo_sdk::clock::TimeFormat::Hours24,
                }
            ));
        }
    }
}
