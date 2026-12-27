//! A day of activities, the days kept for another time, and how both are saved.

use crate::symbols;
use kobo_json::{ObjectBuilder, Value};

/// The most activities in one day. Longer than any day on paper runs, and
/// short enough to page through.
pub const MOST_ACTIVITIES: usize = 40;
pub const MOST_KEPT: usize = 40;
pub const MOST_PHOTOS: usize = 40;
/// The words under a picture, in letters. More would not be read at a glance.
pub const MOST_WORDS: usize = 40;
const VERSION: &str = "1";

/// The picture of an activity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Art {
    /// A bundled symbol, by its place in the table.
    Symbol(usize),
    /// A photo of the owner's, by the name it is kept under.
    Photo(String),
}

impl Art {
    fn saved(&self) -> String {
        match self {
            Self::Symbol(index) => format!("symbol:{}", symbols::get(*index).key),
            Self::Photo(id) => format!("photo:{id}"),
        }
    }

    /// A symbol this version does not have is shown as "not sure yet". The
    /// words beside it are the family's own and say what was meant.
    fn read(text: &str) -> Self {
        match text.split_once(':') {
            Some(("photo", id)) if sound_id(id) => Self::Photo(id.to_owned()),
            Some(("symbol", key)) => {
                Self::Symbol(symbols::find(key).unwrap_or_else(symbols::unsure))
            }
            _ => Self::Symbol(symbols::unsure()),
        }
    }
}

/// Whether `id` is one this app could have made. It becomes part of a file
/// name, so nothing else is let through.
fn sound_id(id: &str) -> bool {
    id.len() == 16 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Activity {
    pub art: Art,
    pub words: String,
    /// Not what usually happens at this point, and marked so.
    pub change: bool,
}

impl Activity {
    pub fn symbol(index: usize) -> Self {
        Self {
            art: Art::Symbol(index),
            words: symbols::get(index).word.to_owned(),
            change: false,
        }
    }
}

/// Words as typed or sent, brought to one line of a sensible length.
pub fn tidy_words(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let line: String = words
        .join(" ")
        .chars()
        .filter(|letter| !letter.is_control())
        .take(MOST_WORDS)
        .collect();
    line.trim_end().to_owned()
}

/// The day on the child's page.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Day {
    pub activities: Vec<Activity>,
    /// The activity that is now. Equal to the length when all are done.
    pub at: usize,
    /// The date the place was last set, in days, so that a new morning can
    /// begin at the beginning.
    pub date: i64,
    /// The kept day it was made from, offered as the name when it is kept.
    pub name: String,
}

impl Day {
    pub fn now(&self) -> Option<&Activity> {
        self.activities.get(self.at)
    }

    pub fn next(&self) -> Option<&Activity> {
        self.activities.get(self.at + 1)
    }

    pub fn is_finished(&self) -> bool {
        !self.activities.is_empty() && self.at >= self.activities.len()
    }

    /// Marks what is now as done. Nothing happens once all are.
    pub fn done(&mut self) -> bool {
        let more = self.at < self.activities.len();
        self.at += usize::from(more);
        more
    }

    /// Adds an activity after `after`, or at the end, and says where it went.
    pub fn add(&mut self, activity: Activity, after: Option<usize>) -> Option<usize> {
        if self.activities.len() >= MOST_ACTIVITIES {
            return None;
        }
        let place = after.map_or(self.activities.len(), |index| {
            (index + 1).min(self.activities.len())
        });
        self.activities.insert(place, activity);
        // Something put in among what is done is done already, and leaves
        // what is now where it was. A day that was finished has one more
        // thing in it only when that thing comes last.
        if place < self.at {
            self.at += 1;
        }
        Some(place)
    }

    pub fn remove(&mut self, index: usize) {
        if index < self.activities.len() {
            self.activities.remove(index);
            self.at -= usize::from(index < self.at);
        }
    }

    /// Changes an activity's place with the one before it. The place that is
    /// now stays where it is: what moves into it becomes now.
    pub fn move_earlier(&mut self, index: usize) -> usize {
        if index == 0 || index >= self.activities.len() {
            return index;
        }
        self.activities.swap(index, index - 1);
        index - 1
    }

    pub fn move_later(&mut self, index: usize) -> usize {
        if index + 1 >= self.activities.len() {
            return index;
        }
        self.activities.swap(index, index + 1);
        index + 1
    }

    /// Begins again when the date is not the one the place was set on.
    pub fn begin(&mut self, today: i64) -> bool {
        let moved = self.at != 0 && self.date != today;
        if moved {
            self.at = 0;
        }
        self.date = today;
        moved
    }
}

/// A day kept to be used again.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Kept {
    pub name: String,
    pub activities: Vec<Activity>,
}

/// A photo of the owner's. The picture itself is a file on the shelf.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Photo {
    pub id: String,
    pub words: String,
}

/// Which pair of words stands over the two pictures. Both are in use, and a
/// child who has learned one of them should go on seeing it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Pair {
    #[default]
    NowNext,
    FirstThen,
}

impl Pair {
    pub const fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::NowNext => ("Now", "Next"),
            Self::FirstThen => ("First", "Then"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Options {
    pub pair: Pair,
    /// Off for a child who is drawn away by the second picture.
    pub next: bool,
    /// The line that says how the day is changed.
    pub reminder: bool,
    /// Whether a new date begins at the first activity.
    pub each_morning: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            pair: Pair::default(),
            next: true,
            reminder: true,
            each_morning: true,
        }
    }
}

/// Everything saved.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Book {
    pub day: Day,
    pub kept: Vec<Kept>,
    pub photos: Vec<Photo>,
    pub options: Options,
}

impl Book {
    /// What somebody opening the app for the first time finds: no day, and
    /// three ordinary ones to start from.
    pub fn first() -> Self {
        let kept = |name: &str, keys: &[&str]| Kept {
            name: name.to_owned(),
            activities: keys
                .iter()
                .filter_map(|key| symbols::find(key))
                .map(Activity::symbol)
                .collect(),
        };
        Self {
            kept: vec![
                kept(
                    "Morning",
                    &[
                        "wake_up",
                        "toilet",
                        "breakfast_1",
                        "brush_teeth",
                        "get_dressed",
                        "put_on_coat",
                        "school",
                    ],
                ),
                kept(
                    "After school",
                    &["house", "break_time_1", "play", "dinner", "childrens_tv"],
                ),
                kept(
                    "Bedtime",
                    &[
                        "bathe",
                        "pyjamas",
                        "brush_teeth",
                        "toilet",
                        "read_book",
                        "bed_time",
                    ],
                ),
            ],
            ..Self::default()
        }
    }

    /// Whether the day on the child's page would be lost by using another.
    pub fn day_is_unkept(&self) -> bool {
        !self.day.activities.is_empty()
            && !self
                .kept
                .iter()
                .any(|kept| kept.activities == self.day.activities)
    }

    /// Keeps the day under `name`, in place of a day already called that.
    /// Says whether there was room.
    pub fn keep(&mut self, name: &str) -> bool {
        let day = Kept {
            name: name.to_owned(),
            activities: self.day.activities.clone(),
        };
        if let Some(same) = self.kept.iter_mut().find(|kept| kept.name == name) {
            *same = day;
        } else if self.kept.len() < MOST_KEPT {
            self.kept.push(day);
        } else {
            return false;
        }
        name.clone_into(&mut self.day.name);
        true
    }

    /// Makes kept day `index` the day on the child's page.
    pub fn take(&mut self, index: usize, today: i64) {
        if let Some(kept) = self.kept.get(index) {
            self.day = Day {
                activities: kept.activities.clone(),
                at: 0,
                date: today,
                name: kept.name.clone(),
            };
        }
    }

    /// How many activities, today and on kept days, show this photo.
    pub fn uses(&self, id: &str) -> usize {
        self.day
            .activities
            .iter()
            .chain(self.kept.iter().flat_map(|kept| &kept.activities))
            .filter(|activity| matches!(&activity.art, Art::Photo(photo) if photo == id))
            .count()
    }

    /// Forgets a photo. An activity that showed it keeps its words and shows
    /// "not sure yet", since an activity that vanished would leave a hole in
    /// somebody's day.
    pub fn forget(&mut self, id: &str) {
        self.photos.retain(|photo| photo.id != id);
        let all = self
            .day
            .activities
            .iter_mut()
            .chain(self.kept.iter_mut().flat_map(|kept| &mut kept.activities));
        for activity in all {
            if matches!(&activity.art, Art::Photo(photo) if photo == id) {
                activity.art = Art::Symbol(symbols::unsure());
            }
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let kept: Vec<Value> = self
            .kept
            .iter()
            .map(|kept| {
                ObjectBuilder::new()
                    .set("name", kept.name.as_str())
                    .set("activities", list(&kept.activities))
                    .build()
            })
            .collect();
        let photos: Vec<Value> = self
            .photos
            .iter()
            .map(|photo| {
                ObjectBuilder::new()
                    .set("id", photo.id.as_str())
                    .set("words", photo.words.as_str())
                    .build()
            })
            .collect();
        let day = ObjectBuilder::new()
            .set("activities", list(&self.day.activities))
            .set("at", self.day.at.to_string())
            .set("date", self.day.date.to_string())
            .set("name", self.day.name.as_str())
            .build();
        let options = ObjectBuilder::new()
            .set("first_then", self.options.pair == Pair::FirstThen)
            .set("next", self.options.next)
            .set("reminder", self.options.reminder)
            .set("each_morning", self.options.each_morning)
            .build();
        ObjectBuilder::new()
            .set("version", VERSION)
            .set("day", day)
            .set("kept", kept)
            .set("photos", photos)
            .set("options", options)
            .build()
            .to_json()
            .into_bytes()
    }

    /// Reads what was saved. Whatever is missing or cannot be read takes its
    /// usual value, so one damaged part does not cost the rest. `None` means
    /// that none of it could be read.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let root = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
        root.get("version")?;
        let day = root.get("day").map(read_day).unwrap_or_default();
        let kept = entries(&root, "kept")
            .iter()
            .filter_map(|entry| {
                let name = tidy_words(entry.get("name")?.as_str()?);
                let activities = activities(entry);
                (!name.is_empty() && !activities.is_empty()).then_some(Kept { name, activities })
            })
            .take(MOST_KEPT)
            .collect();
        let photos = entries(&root, "photos")
            .iter()
            .filter_map(|entry| {
                let id = entry.get("id")?.as_str()?;
                sound_id(id).then(|| Photo {
                    id: id.to_owned(),
                    words: words(entry),
                })
            })
            .take(MOST_PHOTOS)
            .collect();
        let usual = Options::default();
        let on = |name: &str, usual: bool| {
            root.get("options")
                .and_then(|options| options.get(name))
                .and_then(Value::as_bool)
                .unwrap_or(usual)
        };
        let options = Options {
            pair: if on("first_then", false) {
                Pair::FirstThen
            } else {
                Pair::NowNext
            },
            next: on("next", usual.next),
            reminder: on("reminder", usual.reminder),
            each_morning: on("each_morning", usual.each_morning),
        };
        Some(Self {
            day,
            kept,
            photos,
            options,
        })
    }
}

fn list(activities: &[Activity]) -> Vec<Value> {
    activities
        .iter()
        .map(|activity| {
            ObjectBuilder::new()
                .set("art", activity.art.saved())
                .set("words", activity.words.as_str())
                .set("change", activity.change)
                .build()
        })
        .collect()
}

fn entries<'a>(from: &'a Value, name: &str) -> &'a [Value] {
    from.get(name).and_then(Value::as_array).unwrap_or_default()
}

fn words(entry: &Value) -> String {
    let words = entry
        .get("words")
        .and_then(Value::as_str)
        .map(tidy_words)
        .unwrap_or_default();
    if words.is_empty() {
        "Picture".to_owned()
    } else {
        words
    }
}

fn activities(from: &Value) -> Vec<Activity> {
    entries(from, "activities")
        .iter()
        .take(MOST_ACTIVITIES)
        .map(|entry| Activity {
            art: Art::read(entry.get("art").and_then(Value::as_str).unwrap_or_default()),
            words: words(entry),
            change: entry
                .get("change")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
        .collect()
}

fn read_day(from: &Value) -> Day {
    let number = |name: &str| from.get(name).and_then(Value::as_str);
    let activities = activities(from);
    Day {
        at: number("at")
            .and_then(|text| text.parse().ok())
            .unwrap_or(0)
            .min(activities.len()),
        date: number("date")
            .and_then(|text| text.parse().ok())
            .unwrap_or(0),
        name: number("name").map(tidy_words).unwrap_or_default(),
        activities,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(keys: &[&str]) -> Day {
        Day {
            activities: keys
                .iter()
                .map(|key| Activity::symbol(symbols::find(key).expect("a symbol")))
                .collect(),
            ..Day::default()
        }
    }

    fn words(day: &Day) -> Vec<&str> {
        day.activities
            .iter()
            .map(|activity| activity.words.as_str())
            .collect()
    }

    #[test]
    fn done_moves_next_into_now_until_nothing_is_left() {
        let mut day = day(&["toilet", "breakfast_1"]);
        assert_eq!(day.next().expect("next").words, "Breakfast");
        assert!(day.done());
        assert_eq!(day.now().expect("now").words, "Breakfast");
        assert!(day.next().is_none() && !day.is_finished());
        assert!(day.done());
        assert!(day.is_finished() && day.now().is_none());
        assert!(!day.done(), "there is nothing after the end");
        assert_eq!(day.at, 2);
    }

    #[test]
    fn an_empty_day_is_not_a_finished_one() {
        assert!(!Day::default().is_finished());
    }

    #[test]
    fn what_is_now_stays_now_when_the_day_changes_before_it() {
        let mut day = day(&["toilet", "breakfast_1", "school"]);
        day.done();
        day.done();
        let bath = Activity::symbol(symbols::find("bathe").expect("bath"));
        assert_eq!(day.add(bath.clone(), Some(0)), Some(1));
        assert_eq!(day.now().expect("now").words, "School");
        day.remove(0);
        assert_eq!(day.now().expect("now").words, "School");
        assert_eq!(day.add(bath, None), Some(3));
        assert_eq!(words(&day), ["Bath", "Breakfast", "School", "Bath"]);
    }

    #[test]
    fn something_added_to_a_finished_day_is_now() {
        let mut day = day(&["toilet"]);
        day.done();
        let bath = Activity::symbol(symbols::find("bathe").expect("bath"));
        day.add(bath, None);
        assert_eq!(day.now().expect("now").words, "Bath");
    }

    #[test]
    fn a_full_day_takes_no_more() {
        let mut day = day(&["toilet"; MOST_ACTIVITIES]);
        let bath = Activity::symbol(symbols::find("bathe").expect("bath"));
        assert_eq!(day.add(bath, None), None);
        assert_eq!(day.activities.len(), MOST_ACTIVITIES);
    }

    #[test]
    fn moving_stops_at_both_ends_of_the_day() {
        let mut day = day(&["toilet", "breakfast_1", "school"]);
        assert_eq!(day.move_earlier(0), 0);
        assert_eq!(day.move_later(2), 2);
        assert_eq!(day.move_later(0), 1);
        assert_eq!(words(&day), ["Breakfast", "Toilet", "School"]);
        assert_eq!(day.move_earlier(2), 1);
        assert_eq!(words(&day), ["Breakfast", "School", "Toilet"]);
    }

    #[test]
    fn a_new_date_begins_at_the_first_activity_and_the_same_date_does_not() {
        let mut day = day(&["toilet", "breakfast_1"]);
        day.begin(100);
        day.done();
        assert!(!day.begin(100));
        assert_eq!(day.at, 1);
        assert!(day.begin(101));
        assert_eq!((day.at, day.date), (0, 101));
        assert!(!day.begin(102), "nothing was done, so nothing moved");
    }

    #[test]
    fn everything_saved_comes_back() {
        let mut book = Book::first();
        book.take(0, 20_000);
        book.day.done();
        book.day.activities[2].change = true;
        "Walk to school".clone_into(&mut book.day.activities[3].words);
        book.photos.push(Photo {
            id: "0123456789abcdef".to_owned(),
            words: "Our car".to_owned(),
        });
        book.day.activities[4].art = Art::Photo("0123456789abcdef".to_owned());
        book.options = Options {
            pair: Pair::FirstThen,
            next: false,
            reminder: false,
            each_morning: false,
        };
        assert_eq!(Book::decode(&book.encode()), Some(book));
    }

    #[test]
    fn a_save_with_fewer_parts_than_this_version_writes_is_still_read() {
        let early = br#"{"version":"1","day":{"activities":[{"art":"symbol:toilet","words":"Toilet"}],"at":"0"}}"#;
        let book = Book::decode(early).expect("an early save");
        assert_eq!(book.day.now().expect("now").words, "Toilet");
        assert!(!book.day.activities[0].change);
        assert_eq!(book.options, Options::default());
        assert!(book.kept.is_empty());
    }

    #[test]
    fn a_symbol_this_version_lacks_keeps_its_words() {
        let later = br#"{"version":"1","day":{"activities":[{"art":"symbol:moon_base","words":"Space camp"}],"at":"9"}}"#;
        let book = Book::decode(later).expect("a later save");
        assert_eq!(book.day.activities[0].words, "Space camp");
        assert_eq!(book.day.activities[0].art, Art::Symbol(symbols::unsure()));
        assert_eq!(book.day.at, 1, "a place past the end is the end");
    }

    #[test]
    fn a_damaged_save_is_refused_and_a_damaged_part_is_left_out() {
        for damaged in [&b""[..], b"{", b"[]", b"\xff\xfe", b"{\"day\":3}"] {
            assert_eq!(Book::decode(damaged), None);
        }
        let partly = br#"{"version":"1","day":7,"kept":[{"name":"","activities":[]},4],"photos":[{"id":"../../etc","words":"x"}],"options":[]}"#;
        assert_eq!(Book::decode(partly), Some(Book::default()));
    }

    #[test]
    fn keeping_a_day_under_a_used_name_takes_its_place() {
        let mut book = Book::first();
        let before = book.kept.len();
        book.take(0, 1);
        assert!(!book.day_is_unkept());
        book.day.remove(0);
        assert!(book.day_is_unkept());
        assert!(book.keep("Morning"));
        assert_eq!(book.kept.len(), before);
        assert!(!book.day_is_unkept());
        assert!(book.keep("Sports day"));
        assert_eq!(book.kept.len(), before + 1);
        assert_eq!(book.day.name, "Sports day");
    }

    #[test]
    fn forgetting_a_photo_keeps_the_activity_and_its_words() {
        let id = "0123456789abcdef";
        let mut book = Book::first();
        book.photos.push(Photo {
            id: id.to_owned(),
            words: "Our car".to_owned(),
        });
        book.kept[0].activities[0] = Activity {
            art: Art::Photo(id.to_owned()),
            words: "Our car".to_owned(),
            change: false,
        };
        assert_eq!(book.uses(id), 1);
        book.forget(id);
        assert_eq!(book.uses(id), 0);
        assert!(book.photos.is_empty());
        assert_eq!(book.kept[0].activities[0].words, "Our car");
    }

    #[test]
    fn the_first_days_are_whole() {
        let sizes: Vec<usize> = Book::first()
            .kept
            .iter()
            .map(|kept| kept.activities.len())
            .collect();
        assert_eq!(sizes, [7, 5, 6]);
    }

    #[test]
    fn typed_words_are_brought_to_one_short_line() {
        assert_eq!(tidy_words("  Go \n to\tNana's "), "Go to Nana's");
        assert_eq!(tidy_words(&"a".repeat(90)).chars().count(), MOST_WORDS);
    }
}
