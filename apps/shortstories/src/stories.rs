//! The stories, read from the table that `make/find.py` makes from the files
//! at Project Gutenberg.

use std::sync::LazyLock;

/// One story and what is needed to find it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Story {
    /// A short name of its own, which its text and its place are kept under.
    pub key: &'static str,
    /// The number at Project Gutenberg of the collection it is in.
    pub file: u32,
    pub title: &'static str,
    pub author: &'static str,
    /// Empty for a story written in English.
    pub translator: &'static str,
    /// The language of the text, for breaking words at the ends of lines.
    pub language: &'static str,
    /// The first and the last words, which are how it is found in its file.
    pub opening: &'static str,
    pub closing: &'static str,
    pub words: u32,
    /// How many thousands of bytes of the file come over before it is whole.
    pub thousands: u32,
    /// The letters of [`KINDS`] that it is.
    pub kinds: &'static str,
    /// How it begins, a paragraph after each mark of [`PARAGRAPH`].
    pub start: &'static str,
}

/// Stands between two paragraphs of the start of a story.
pub const PARAGRAPH: char = '\u{1}';

/// The longest a story of each length takes, in minutes, and what the length
/// is called.
pub const BANDS: [(u32, &str); 4] = [
    (10, "Up to 10 minutes"),
    (20, "10 to 20 minutes"),
    (40, "20 to 40 minutes"),
    (u32::MAX, "Up to an hour"),
];

/// The kinds of story, by the letters the table marks them with.
pub const KINDS: [(&str, &str); 12] = [
    ("G", "Ghosts"),
    ("D", "Crime and detection"),
    ("X", "The strange"),
    ("C", "Comedy"),
    ("L", "Love"),
    ("T", "A twist at the end"),
    ("P", "Everyday lives"),
    ("W", "War"),
    ("SN", "Sea and far places"),
    ("F", "Tales and legends"),
    ("H", "Christmas and winter"),
    ("A", "For reading aloud"),
];

static TABLE: LazyLock<String> = LazyLock::new(|| {
    let bytes = miniz_oxide::inflate::decompress_to_vec(include_bytes!("stories.z"));
    String::from_utf8(bytes.unwrap_or_default()).unwrap_or_default()
});

static STORIES: LazyLock<Vec<Story>> =
    LazyLock::new(|| TABLE.as_str().lines().filter_map(parse).collect());

/// Every story, in the order they stand on a shelf: the ones most people have
/// heard of, and then one by each author in turn.
pub fn all() -> &'static [Story] {
    &STORIES
}

pub fn find(key: &str) -> Option<&'static Story> {
    STORIES.iter().find(|story| story.key == key)
}

/// The most stories kept from one file when one of them is asked for. A
/// collection may have thirty, and cleaning them all would take longer than
/// the fetching does.
const MOST_TOGETHER: usize = 12;

/// A story and the ones that come over with it: those that stand before it in
/// the same file, so that they cost no more to fetch.
pub fn with(story: &'static Story) -> Vec<&'static Story> {
    let others = STORIES.iter().filter(|other| {
        other.file == story.file && other.thousands <= story.thousands && other.key != story.key
    });
    std::iter::once(story)
        .chain(others.take(MOST_TOGETHER - 1))
        .collect()
}

fn parse(line: &'static str) -> Option<Story> {
    let mut fields = line.split('\t');
    let mut text = || fields.next();
    Some(Story {
        key: text()?,
        file: text()?.parse().ok()?,
        title: text()?,
        author: text()?,
        translator: text()?,
        language: text()?,
        opening: text()?,
        closing: text()?,
        words: text()?.parse().ok()?,
        thousands: text()?.parse().ok()?,
        kinds: text()?,
        start: text()?,
    })
}

impl Story {
    pub const fn minutes(&self) -> u32 {
        kobo_classics::minutes(self.words)
    }

    /// Whether it is of a kind, or of one of several kinds.
    pub fn is(&self, kinds: &str) -> bool {
        kinds.chars().any(|kind| self.kinds.contains(kind))
    }

    /// Which length it has: the first with room for it.
    pub fn band(&self) -> usize {
        BANDS
            .iter()
            .position(|(most, _)| self.minutes() <= *most)
            .unwrap_or(BANDS.len() - 1)
    }

    /// Who wrote it, and who put it into English.
    pub fn by(&self) -> String {
        if self.translator.is_empty() {
            self.author.to_owned()
        } else {
            format!("{}, translated by {}", self.author, self.translator)
        }
    }

    /// The name its text is kept under.
    pub fn text_name(&self) -> String {
        format!("{}.txt", self.key)
    }
}

/// Thousands of bytes, as a size people read.
pub fn size(thousands: u32) -> String {
    if thousands < 1_000 {
        format!("{thousands} KB")
    } else {
        let tenths = (thousands + 50) / 100;
        format!("{}.{} MB", tenths / 10, tenths % 10)
    }
}

#[cfg(test)]
mod tests {
    use super::{all, find, size, with, BANDS, KINDS, MOST_TOGETHER, TABLE};
    use std::collections::BTreeSet;

    #[test]
    fn every_line_of_the_table_is_a_story_with_a_name_of_its_own() {
        assert_eq!(all().len(), TABLE.lines().count());
        assert!(all().len() >= 1_000, "{}", all().len());
        let keys: BTreeSet<&str> = all().iter().map(|story| story.key).collect();
        assert_eq!(keys.len(), all().len());
        for story in all() {
            assert!(!story.title.is_empty() && !story.author.is_empty());
            assert!(!story.opening.is_empty() && !story.closing.is_empty());
            // The shelf takes only these characters in a name.
            assert!(
                story
                    .key
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte == b'-'),
                "{}",
                story.key
            );
            assert!(!story.kinds.is_empty(), "{} is of no kind", story.key);
        }
    }

    /// A saved place is kept under the key of its story and counted in the
    /// blocks between its first and last words, so none of the three may
    /// change for a story the app has once been given out with.
    #[test]
    fn the_stories_of_the_first_version_are_found_as_they_were() {
        let mut count = 0;
        for line in include_str!("../make/first.txt")
            .lines()
            .filter(|line| !line.starts_with('#'))
        {
            let fields: Vec<&str> = line.split('\t').collect();
            let story = find(fields[0]).expect("a story of the first version");
            assert_eq!(story.file.to_string(), fields[1], "{}", story.key);
            assert_eq!((story.opening, story.closing), (fields[6], fields[7]));
            count += 1;
        }
        assert!(count >= 71, "{count}");
    }

    #[test]
    fn every_kind_and_every_length_has_plenty_to_choose_from() {
        for (marks, name) in KINDS {
            let count = all().iter().filter(|story| story.is(marks)).count();
            assert!(count >= 25, "{count} of {name}");
        }
        for (band, (_, name)) in BANDS.iter().enumerate() {
            let count = all().iter().filter(|story| story.band() == band).count();
            assert!(count >= 60, "{count} of {name}");
        }
    }

    #[test]
    fn a_story_first_told_in_another_language_names_who_translated_it() {
        for story in all() {
            let abroad = [
                "Anton Chekhov",
                "Guy de Maupassant",
                "Selma Lagerlöf",
                "Ryūnosuke Akutagawa",
                "Nikolai Gogol",
                "Maxim Gorky",
            ];
            if abroad.contains(&story.author) {
                assert!(!story.translator.is_empty(), "{}", story.key);
            }
        }
    }

    #[test]
    fn a_story_brings_the_ones_before_it_in_its_file_and_costs_no_more() {
        for story in all() {
            let together = with(story);
            assert_eq!(together[0], story);
            assert!(together.len() <= MOST_TOGETHER);
            assert!(together
                .iter()
                .all(|other| other.file == story.file && other.thousands <= story.thousands));
        }
        let araby = find("araby").expect("a story of the list");
        assert!(with(araby).iter().any(|story| story.key == "eveline"));
        assert!(find("no-such-story").is_none());
    }

    #[test]
    fn sizes_are_written_the_way_people_say_them() {
        assert_eq!(size(53), "53 KB");
        assert_eq!(size(1_049), "1.0 MB");
        assert_eq!(size(7_360), "7.4 MB");
    }
}
