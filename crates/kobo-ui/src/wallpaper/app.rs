//! Wallpapers an application adds, such as the day's poem.
//!
//! An application is not run while the reader sleeps: it would have to be
//! started in its jail, on one slow core, by a reader trying to go to sleep.
//! So it says beforehand what each day's page holds, in one record kept in
//! its own store, and the runtime sets the page for the day it is. The
//! application needs no permission and no code of its own for this, and a
//! record written once goes on turning its pages for months without it.
//!
//! The words are the application's and the setting is Cobalt's. Every page
//! fits its panel, and what one application writes can never draw over the
//! battery's warning or pass for another's.

use super::scene::{day_of, ground, page_width, put, weekday, MONTHS, WEEKDAYS};
use super::{whole, SleepMoment};
use crate::lettering::{Cut, Style};
use crate::{Face, Surface};
use std::fmt::Write as _;

/// One page of a wallpaper: what is shown for one day.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AppPage {
    /// The day it is for, as `2026-12-30`. A page without one is shown on
    /// days no dated page is for.
    pub date: Option<String>,
    pub heading: String,
    /// The page's lines, set as they are. An empty one is a space between
    /// stanzas or paragraphs.
    pub lines: Vec<String>,
    /// Who or what it is from, in italic at the end.
    pub credit: String,
}

/// What an application writes under [`AppWallpaper::KEY`].
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AppWallpaper {
    /// Its name among the wallpapers in Settings.
    pub title: String,
    /// One line saying what it shows and when it changes.
    pub hint: String,
    pub pages: Vec<AppPage>,
}

const FIRST_LINE: &str = "cobalt-wallpaper 1";

impl AppWallpaper {
    /// The store key the record is kept under.
    pub const KEY: &'static str = "wallpaper-v1";
    /// The most pages read: a year of days and a little over.
    pub const MOST_PAGES: usize = 400;
    /// The most lines on one page, the spaces between stanzas among them.
    /// More than this cannot be read across a table at any size that fits.
    pub const MOST_LINES: usize = 32;
    const MOST_LETTERS: usize = 160;

    /// The record as it is kept: a field a line, its name before the first
    /// tab, so a record written for a later Cobalt still reads here with the
    /// fields this one knows.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut text = format!("{FIRST_LINE}\n");
        let mut field = |name: &str, value: &str| {
            let _ = writeln!(text, "{name}\t{}", clean(value));
        };
        field("title", &self.title);
        field("hint", &self.hint);
        for page in self.pages.iter().take(Self::MOST_PAGES) {
            field("page", page.date.as_deref().unwrap_or_default());
            field("heading", &page.heading);
            for line in page.lines.iter().take(Self::MOST_LINES) {
                field("line", line);
            }
            field("credit", &page.credit);
        }
        text.into_bytes()
    }

    /// The record read back, or `None` when it is not one, or has no name or
    /// nothing to show.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut rows = std::str::from_utf8(bytes).ok()?.lines();
        if rows.next()? != FIRST_LINE {
            return None;
        }
        let mut wallpaper = Self::default();
        for row in rows {
            let (name, value) = row.split_once('\t').unwrap_or((row, ""));
            let value = clean(value);
            match (name, wallpaper.pages.last_mut()) {
                ("title", None) => wallpaper.title = value,
                ("hint", None) => wallpaper.hint = value,
                ("page", _) => {
                    if wallpaper.pages.len() == Self::MOST_PAGES {
                        break;
                    }
                    wallpaper.pages.push(AppPage {
                        date: (!value.is_empty()).then_some(value),
                        ..AppPage::default()
                    });
                }
                ("heading", Some(page)) => page.heading = value,
                ("line", Some(page)) if page.lines.len() < Self::MOST_LINES => {
                    page.lines.push(value);
                }
                ("credit", Some(page)) => page.credit = value,
                _ => {}
            }
        }
        wallpaper
            .pages
            .retain(|page| page.lines.iter().any(|line| !line.is_empty()));
        (!wallpaper.title.is_empty() && !wallpaper.pages.is_empty()).then_some(wallpaper)
    }

    /// The page for the day `moment` falls on.
    ///
    /// The page dated that day comes first. On any other day the pages are
    /// taken in turn, a different one each day, so an application nobody has
    /// opened since its last date still changes its wallpaper every morning.
    #[must_use]
    pub fn page(&self, moment: SleepMoment) -> Option<&AppPage> {
        let today = moment.date();
        if let Some(page) = self
            .pages
            .iter()
            .find(|page| page.date.as_deref() == Some(today.as_str()))
        {
            return Some(page);
        }
        let undated = self.pages.iter().filter(|page| page.date.is_none()).count();
        let turn = |count: usize| {
            usize::try_from(
                moment
                    .day_number()
                    .rem_euclid(i64::try_from(count).unwrap_or(1).max(1)),
            )
            .unwrap_or(0)
        };
        if undated > 0 {
            return self
                .pages
                .iter()
                .filter(|page| page.date.is_none())
                .nth(turn(undated));
        }
        self.pages.get(turn(self.pages.len()))
    }
}

/// Keeps a field on its line and no longer than a page could show.
fn clean(value: &str) -> String {
    value
        .chars()
        .take(AppWallpaper::MOST_LETTERS)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .trim_end()
        .to_owned()
}

/// A wallpaper an installed application has on offer, as Settings and a
/// computer are told of it: whose it is, and the one page to show now.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct OfferedWallpaper {
    /// The application's id.
    pub app: String,
    /// Its name, set at the foot of the page.
    pub label: String,
    pub title: String,
    pub hint: String,
    pub page: AppPage,
}

impl OfferedWallpaper {
    /// The key Settings asks the runtime for every offer under. Read only,
    /// and answered to Settings alone: these are other applications' words.
    pub const KEY: &'static str = "app-wallpapers-v1";
    /// What a choice of one of these begins with, before the id.
    pub const PREFIX: &'static str = "app.";

    /// A name for an application known only by its id, on a computer that has
    /// the record and not the package it came with.
    #[must_use]
    pub fn label_from_id(id: &str) -> String {
        let words = id.replace('-', " ");
        let mut letters = words.chars();
        letters
            .next()
            .map(|first| first.to_uppercase().chain(letters).collect())
            .unwrap_or_default()
    }

    /// What is kept as the choice when this is chosen.
    #[must_use]
    pub fn name(&self) -> String {
        format!("{}{}", Self::PREFIX, self.app)
    }

    /// The application a kept choice names, if it names one.
    #[must_use]
    pub fn app_of(choice: &str) -> Option<&str> {
        let id = choice.trim().strip_prefix(Self::PREFIX)?;
        (!id.is_empty()
            && id.len() <= 64
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
        .then_some(id)
    }

    /// What `app` offers on the day `moment` falls on, from its own record.
    #[must_use]
    pub fn of(app: &str, label: &str, record: &[u8], moment: SleepMoment) -> Option<Self> {
        let wallpaper = AppWallpaper::decode(record)?;
        Some(Self {
            app: app.to_owned(),
            label: label.to_owned(),
            page: wallpaper.page(moment)?.clone(),
            title: wallpaper.title,
            hint: wallpaper.hint,
        })
    }

    /// Every offer in one value, each application's under its own line.
    #[must_use]
    pub fn encode_all(offers: &[Self]) -> Vec<u8> {
        let mut text = Vec::new();
        for offer in offers {
            text.extend_from_slice(
                format!("app\t{}\t{}\n", clean(&offer.app), clean(&offer.label)).as_bytes(),
            );
            text.extend_from_slice(
                &AppWallpaper {
                    title: offer.title.clone(),
                    hint: offer.hint.clone(),
                    pages: vec![AppPage {
                        date: None,
                        ..offer.page.clone()
                    }],
                }
                .encode(),
            );
        }
        text
    }

    #[must_use]
    pub fn decode_all(bytes: &[u8]) -> Vec<Self> {
        let Ok(text) = std::str::from_utf8(bytes) else {
            return Vec::new();
        };
        text.split("app\t")
            .filter_map(|entry| {
                let (whose, record) = entry.split_once('\n')?;
                let (app, label) = whose.split_once('\t')?;
                let mut wallpaper = AppWallpaper::decode(record.as_bytes())?;
                Self::app_of(&format!("{}{app}", Self::PREFIX))?;
                Some(Self {
                    app: app.to_owned(),
                    label: label.to_owned(),
                    title: wallpaper.title,
                    hint: wallpaper.hint,
                    page: wallpaper.pages.swap_remove(0),
                })
            })
            .collect()
    }

    /// Draws the page over the whole of `surface`, with the battery's `note`
    /// at the foot when there is one.
    pub fn draw(
        &self,
        surface: &mut Surface,
        colour: bool,
        moment: SleepMoment,
        note: Option<&str>,
    ) {
        const INK: [u8; 3] = [17; 3];
        const QUIET: [u8; 3] = [85; 3];
        ground(surface, colour, [255; 3]);
        let across = i32::try_from(surface.width).unwrap_or(0);
        let down = i32::try_from(surface.height).unwrap_or(0);
        if across < 60 || down < 80 {
            return;
        }
        let unit = page_width(surface.width, surface.height) / 1000.0;
        let px = |thousandths: i16| {
            i32::try_from(whole(f32::from(thousandths) * unit))
                .unwrap_or(i32::MAX)
                .max(1)
        };
        let left = px(121).max((across - px(1000)) / 2 + px(121));
        let room = across - left - px(121);

        let day = day_of(moment.day_number());
        let date = format!(
            "{} {} {}",
            WEEKDAYS[weekday(moment.day_number())],
            day.date,
            MONTHS[usize::from(day.month) - 1],
        );
        let dateline = Style::new(Face::Text, Cut::Heavy, px(17));
        let mut pen = down * 13 / 100;
        dateline.spaced(surface, &date, (left, pen), px(5), QUIET);

        let foot = Style::new(Face::Text, Cut::Regular, px(18));
        let last = down - px(84);
        foot.draw(
            surface,
            &self.label,
            (across - px(121) - foot.width(&self.label), last),
            QUIET,
        );
        if let Some(note) = note {
            foot.draw(surface, note, (left, last), INK);
        }

        if !self.page.heading.is_empty() {
            let heading = [60, 52, 45, 38]
                .into_iter()
                .map(|size| Style::new(Face::Reading, Cut::Heavy, px(size)))
                .find(|style| style.wrap(&self.page.heading, room).len() == 1)
                .unwrap_or(Style::new(Face::Reading, Cut::Heavy, px(38)));
            pen += px(48);
            for line in heading.opening(&self.page.heading, room, 3) {
                pen += heading.cap * 17 / 10;
                heading.draw(surface, &line, (left, pen), [0; 3]);
            }
        }
        pen += px(46);

        // The largest size at which the whole page fits, the credit with it.
        // A page is written to fit; one that does not at the smallest loses
        // its last lines to an ellipsis rather than its letters to the edge.
        let ending = px(110);
        let floor = last - px(60);
        let sizes = [30, 27, 24, 21, 18, 15];
        let body_of = |size: i16| Style::new(Face::Reading, Cut::Regular, px(size));
        let step = |style: Style| (style.cap * 21 / 10, style.cap * 12 / 10);
        let (style, rows) = sizes
            .into_iter()
            .map(|size| {
                let style = body_of(size);
                (style, self.rows(style, room))
            })
            .find(|(style, rows)| {
                let (line, gap) = step(*style);
                pen + height(rows, line, gap) + ending <= floor
            })
            .unwrap_or_else(|| (body_of(15), self.rows(body_of(15), room)));
        let (line, gap) = step(style);
        for (at, row) in rows.iter().enumerate() {
            let Some((indent, words)) = row else {
                pen += gap;
                continue;
            };
            pen += line;
            let more = rows[at + 1..].iter().any(Option::is_some);
            if more && pen + line + ending > floor {
                style.draw(surface, "…", (left, pen), INK);
                break;
            }
            style.draw(surface, words, (left + indent, pen), INK);
        }
        if !self.page.credit.is_empty() {
            for y in pen + px(56)..pen + px(56) + px(4).max(2) {
                for x in left..left + px(84) {
                    put(surface, x, y, INK, 255);
                }
            }
            let credit = Style::new(Face::Reading, Cut::Italic, px(27));
            let words = credit.shortened(&self.page.credit, room, false);
            credit.draw(surface, &words, (left, pen + ending), INK);
        }
    }

    /// The page's lines as they are set: a line too long for the panel goes
    /// on under itself, set in, so it is never taken for the next line of a
    /// poem. `None` is the space between stanzas.
    fn rows(&self, style: Style, room: i32) -> Vec<Option<(i32, String)>> {
        let hang = style.cap * 2;
        let mut rows = Vec::new();
        for line in &self.page.lines {
            if line.trim().is_empty() {
                rows.push(None);
                continue;
            }
            // Spaces a poet opened a line with are part of how it is set.
            let words = line.trim_start();
            let lead = i32::try_from(line.len() - words.len()).unwrap_or(0).min(12);
            let indent = lead * style.cap / 2;
            let mut wrapped = style.wrap(words, room - indent - hang).into_iter();
            if style.width(words) <= room - indent {
                rows.push(Some((indent, words.to_owned())));
                continue;
            }
            if let Some(first) = wrapped.next() {
                rows.push(Some((indent, first)));
            }
            rows.extend(wrapped.map(|rest| Some((indent + hang, rest))));
        }
        while rows.last().is_some_and(Option::is_none) {
            rows.pop();
        }
        rows
    }
}

fn height(rows: &[Option<(i32, String)>], line: i32, gap: i32) -> i32 {
    rows.iter()
        .map(|row| if row.is_some() { line } else { gap })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(day: i64) -> SleepMoment {
        SleepMoment {
            unix: day * 86_400 + 3_600,
            offset_minutes: 330,
            time_format: crate::TimeFormat::Hours24,
        }
    }

    fn page(date: Option<&str>, line: &str) -> AppPage {
        AppPage {
            date: date.map(str::to_owned),
            heading: "Hope".to_owned(),
            lines: vec![
                line.to_owned(),
                String::new(),
                "  And never stops".to_owned(),
            ],
            credit: "Emily Dickinson".to_owned(),
        }
    }

    fn poems(pages: Vec<AppPage>) -> AppWallpaper {
        AppWallpaper {
            title: "Poem of the day".to_owned(),
            hint: "A new poem each day.".to_owned(),
            pages,
        }
    }

    #[test]
    fn a_record_reads_back_as_it_was_written_with_its_gaps_and_indents() {
        let kept = poems(vec![page(Some("2026-12-30"), "One"), page(None, "Two")]);
        assert_eq!(AppWallpaper::decode(&kept.encode()), Some(kept));
    }

    #[test]
    fn a_field_this_cobalt_does_not_know_is_passed_over() {
        let mut bytes = poems(vec![page(None, "One")]).encode();
        bytes.extend_from_slice(b"sparkle\tyes\n");
        let read = AppWallpaper::decode(&bytes).expect("still a record");
        assert_eq!(read.pages.len(), 1);
    }

    #[test]
    fn something_that_is_not_a_record_or_shows_nothing_is_refused() {
        assert!(AppWallpaper::decode(b"").is_none());
        assert!(AppWallpaper::decode(&[0xff, 0xfe]).is_none());
        assert!(AppWallpaper::decode(b"title\tPoem\n").is_none());
        assert!(AppWallpaper::decode(&poems(Vec::new()).encode()).is_none());
        let blank = AppPage::default();
        assert!(AppWallpaper::decode(&poems(vec![blank]).encode()).is_none());
    }

    #[test]
    fn a_line_break_inside_a_field_cannot_forge_another_field() {
        let forged = poems(vec![page(None, "One\npage\t2026-01-01\napp\tsettings\tS")]);
        let read = AppWallpaper::decode(&forged.encode()).expect("a record");
        assert_eq!(read.pages.len(), 1);
    }

    #[test]
    fn the_page_dated_today_is_shown_and_other_days_take_turns() {
        let today = at(20_817);
        let dated = today.date();
        let kept = poems(vec![
            page(None, "One"),
            page(Some(&dated), "Today"),
            page(None, "Two"),
        ]);
        assert_eq!(kept.page(today).map(|p| p.lines[0].as_str()), Some("Today"));
        let next: Vec<_> = (1..5)
            .map(|day| kept.page(at(20_817 + day)).unwrap().lines[0].clone())
            .collect();
        assert!(next.iter().all(|line| line != "Today"));
        assert!(next.windows(2).all(|pair| pair[0] != pair[1]));
    }

    #[test]
    fn a_record_whose_dates_have_all_passed_still_changes_every_day() {
        let kept = poems(vec![
            page(Some("2020-01-01"), "One"),
            page(Some("2020-01-02"), "Two"),
            page(Some("2020-01-03"), "Three"),
        ]);
        let shown: Vec<_> = (0..6)
            .map(|day| kept.page(at(20_817 + day)).unwrap().lines[0].clone())
            .collect();
        assert!(shown.windows(2).all(|pair| pair[0] != pair[1]));
        assert_eq!(shown[..3], shown[3..]);
    }

    #[test]
    fn a_choice_names_an_app_only_when_it_could_be_one() {
        assert_eq!(OfferedWallpaper::app_of("app.verses\n"), Some("verses"));
        for bad in ["app.", "app.../../x", "verses", "app.A b", "frame.a.png"] {
            assert_eq!(OfferedWallpaper::app_of(bad), None, "{bad}");
        }
    }

    #[test]
    fn every_offer_reads_back_with_the_page_for_the_day() {
        let record = poems(vec![page(None, "One")]).encode();
        let offers = vec![
            OfferedWallpaper::of("verses", "Verses", &record, at(20_817)).unwrap(),
            OfferedWallpaper::of("on-this-day", "On this day", &record, at(20_817)).unwrap(),
        ];
        let read = OfferedWallpaper::decode_all(&OfferedWallpaper::encode_all(&offers));
        assert_eq!(read, offers);
    }
}
