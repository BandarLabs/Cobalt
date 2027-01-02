//! What Books and Audiobooks leave for Home to show: the book somebody is in
//! the middle of, what is waiting after it, and their covers.
//!
//! Home cannot ask for these. A library belongs to the application that
//! reads it, and Home is not one that does. So the application writes down
//! the little that is shown, in its own store, and the runtime answers Home
//! from there. An application that was removed takes its answer with it.
//!
//! The words and the pictures are kept apart, because the page somebody is on
//! changes every time a book is closed and its cover does not.

use kobo_image::Picture;

/// The key the words are under, in the application's own store.
pub const WORDS: &str = "on-home";
/// How many of its things an application may put forward.
pub const MOST: usize = 2;
/// The widest cover kept. As wide as Home shows one, and small enough that
/// one in colour fits a stored value.
pub const COVER_ACROSS: u32 = 236;
/// The tallest, for the same reason.
const COVER_DOWN: u32 = 354;
const MAGIC: &[u8; 4] = b"HOM1";

/// The key of the `nth` cover, in the application's own store.
#[must_use]
pub fn cover_key(nth: usize) -> String {
    format!("on-home-cover-{nth}")
}

/// What Home asks for a newer Cobalt by. The runtime answers it, with
/// [`Newer`] as text, and nothing when there is none.
pub const UPDATE: &str = "home-update";

/// A newer Cobalt, and how far along it is.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Newer {
    /// Published, and not on this reader. Only said where Cobalt does not
    /// update itself, because where it does this lasts a few minutes.
    Published(String),
    /// On this reader, and running from the next start.
    Ready(String),
}

impl Newer {
    #[must_use]
    pub fn encode(&self) -> String {
        match self {
            Self::Published(version) => format!("published {version}"),
            Self::Ready(version) => format!("ready {version}"),
        }
    }

    #[must_use]
    pub fn decode(kept: &[u8]) -> Option<Self> {
        let (how, version) = std::str::from_utf8(kept).ok()?.split_once(' ')?;
        if version.is_empty() || version.len() > 24 {
            return None;
        }
        match how {
            "published" => Some(Self::Published(version.to_owned())),
            "ready" => Some(Self::Ready(version.to_owned())),
            _ => None,
        }
    }
}

/// The applications that may, and what Home asks for each by.
const SAYS: [(&str, &str); 2] = [("home-books", "books"), ("home-audio", "audiobook")];

/// What Home asks for the words of `app` by.
#[must_use]
pub fn asked(app: &str) -> Option<String> {
    SAYS.iter()
        .find(|(_, name)| *name == app)
        .map(|(key, _)| (*key).to_owned())
}

/// What Home asks for the `nth` cover of `app` by.
#[must_use]
pub fn asked_cover(app: &str, nth: usize) -> Option<String> {
    asked(app).map(|key| format!("{key}-{nth}"))
}

/// Whose store holds what Home asked for under `key`, and what it is called
/// there. `None` for a key that is Home's own.
#[must_use]
pub fn answered_by(key: &str) -> Option<(&str, String)> {
    if let Some(id) = key.strip_prefix(DISPLAY_PREFIX) {
        return display_key(id).map(|_| (id, DISPLAY.to_owned()));
    }
    SAYS.iter().find_map(|(ask, app)| {
        let rest = key.strip_prefix(ask)?;
        if rest.is_empty() {
            return Some((*app, WORDS.to_owned()));
        }
        let nth: usize = rest.strip_prefix('-')?.parse().ok()?;
        (nth < MOST).then(|| (*app, cover_key(nth)))
    })
}

/// Only this one public record in a provider's store is shared with Home.
pub const DISPLAY: &str = "home-display-v1";
/// Home stores just one provider id. The host remembers it on load/save.
pub const SELECTED: &str = "selected-display";
/// Private place notifications. Neither changes the foreground application.
pub const REQUEST: &str = "cobalt-request-display";
pub const CHANGED: &str = "cobalt-display-changed-";
pub const DISPLAY_PREFIX: &str = "display-of-";

#[must_use]
pub fn display_key(id: &str) -> Option<String> {
    HomeDisplay::valid_place(id).then(|| format!("{DISPLAY_PREFIX}{id}"))
}

/// A static snapshot. Only its publishing app can receive the tap.
/// No executable content, markup, file names or arbitrary launch arguments.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HomeDisplay {
    pub title: String,
    pub value: String,
    pub detail: String,
    pub grey: Vec<u8>,
    place: Option<String>,
}

impl HomeDisplay {
    pub const SIDE: u32 = 320;
    #[must_use]
    pub fn new(title: impl AsRef<str>, value: impl AsRef<str>, detail: impl AsRef<str>) -> Self {
        let line = |s: &str| s.chars().filter(|c| !c.is_control()).take(96).collect();
        Self {
            title: line(title.as_ref()),
            value: line(value.as_ref()),
            detail: line(detail.as_ref()),
            grey: Vec::new(),
            place: None,
        }
    }

    /// Link to an existing place in the publishing app. Use the same
    /// alphabet and length as `Context::launch_at`. Old snapshots omit it.
    #[must_use]
    pub fn at(mut self, place: impl Into<String>) -> Self {
        let place = place.into();
        self.place = Self::valid_place(&place).then_some(place);
        self
    }

    fn valid_place(place: &str) -> bool {
        (1..=32).contains(&place.len())
            && place
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    }

    #[must_use]
    pub fn place(&self) -> &str {
        self.place.as_deref().unwrap_or("home-display")
    }

    /// Optional square of ink for a diagram, photograph or chart.
    #[must_use]
    pub fn illustrated(mut self, draw: impl FnOnce(&mut crate::Drawing)) -> Self {
        let mut page = crate::Drawing::on(
            crate::Room {
                width: Self::SIDE,
                height: Self::SIDE,
                across: 320,
            },
            false,
        );
        draw(&mut page);
        if let Some(image) = page.finish() {
            self.grey = image.into_planes().0;
        }
        self
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut data = format!("{}\n{}\n{}\n", self.title, self.value, self.detail).into_bytes();
        if let Some(place) = &self.place {
            data.extend_from_slice(place.as_bytes());
            data.push(b'\n');
        }
        data.extend_from_slice(&self.grey);
        data
    }

    #[must_use]
    pub fn decode(data: &[u8]) -> Option<Self> {
        let mut fields = data.splitn(4, |&b| b == b'\n');
        let mut next = || {
            let line = std::str::from_utf8(fields.next()?).ok()?;
            (line.len() <= 384 && line.chars().count() <= 96 && !line.chars().any(char::is_control))
                .then_some(line)
        };
        let mut display = Self::new(next()?, next()?, next()?);
        let rest = fields.next()?;
        let pixels = if matches!(rest.len(), 0 | 102_400) {
            rest
        } else {
            let mut parts = rest.splitn(2, |&byte| byte == b'\n');
            let place = std::str::from_utf8(parts.next()?).ok()?;
            if !Self::valid_place(place) {
                return None;
            }
            display.place = Some(place.into());
            parts.next()?
        };
        if display.title.trim().is_empty() || !matches!(pixels.len(), 0 | 102_400) {
            return None;
        }
        display.grey = pixels.to_vec();
        Some(display)
    }
}

/// Suggestions for first use. Independent apps appear automatically after publishing.
pub const SUGGESTIONS: [(&str, &str); 11] = [
    ("lichess", "Chess puzzle"),
    ("browser", "Search the web"),
    ("homepanel", "Sensor reading"),
    ("todo", "Open tasks"),
    ("habits", "Daily progress"),
    ("rss", "Unread articles"),
    ("sudoku", "Sudoku grid"),
    ("nonograms", "Puzzles solved"),
    ("draft", "Continue writing"),
    ("deck", "Control pages"),
    ("frame", "A favourite photo"),
];

/// A file's name as words, for a book with no title of its own.
///
/// Files are often saved with their words joined, `a-string-into-the-sky`,
/// and a page of covers lettered like that reads as a folder and not as a
/// shelf. A name with spaces in it is somebody's own and is left as it is,
/// and so is one like `Catch-22`, where the dash belongs to it.
#[must_use]
pub fn readable_title(name: &str) -> String {
    let words: Vec<&str> = name
        .split(['-', '_'])
        .filter(|word| !word.is_empty())
        .collect();
    let joined = words.len() > 2 || name.starts_with(char::is_lowercase);
    if name.contains(' ') || words.len() < 2 || !joined {
        return name.to_owned();
    }
    let words = words.join(" ");
    let mut characters = words.chars();
    characters.next().map_or_else(
        || name.to_owned(),
        |first| first.to_uppercase().chain(characters).collect(),
    )
}

/// Something to go back to, as Home says it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct OnHome {
    /// What the application calls it, which is also what it is opened by.
    pub id: String,
    pub title: String,
    pub author: String,
    /// How far in it is, in words.
    pub state: String,
    /// How far in, of a thousand, once it has been opened.
    pub read: Option<u16>,
    /// When it was last open, in seconds, or 0 when it has not been.
    pub opened: u64,
}

impl OnHome {
    /// One thing to a line and a tab between its parts, none of which can
    /// hold either.
    #[must_use]
    pub fn encode_all(things: &[Self]) -> Vec<u8> {
        let plain = |words: &str| words.replace(['\t', '\n', '\r'], " ");
        things
            .iter()
            .take(MOST)
            .map(|thing| {
                format!(
                    "{}\t{}\t{}\t{}\t{}\t{}",
                    plain(&thing.id),
                    plain(&thing.title),
                    plain(&thing.author),
                    plain(&thing.state),
                    thing.read.map(|read| read.to_string()).unwrap_or_default(),
                    thing.opened
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
            .into_bytes()
    }

    /// Reads them back, leaving out any line that is not one.
    #[must_use]
    pub fn decode_all(bytes: &[u8]) -> Vec<Self> {
        String::from_utf8_lossy(bytes)
            .lines()
            .filter_map(|line| {
                let parts: Vec<&str> = line.split('\t').collect();
                let [id, title, author, state, read, opened] = parts[..] else {
                    return None;
                };
                (!id.is_empty() && !title.is_empty()).then(|| Self {
                    id: id.to_owned(),
                    title: title.to_owned(),
                    author: author.to_owned(),
                    state: state.to_owned(),
                    read: read.parse().ok().filter(|read| *read <= 1000),
                    opened: opened.parse().unwrap_or(0),
                })
            })
            .take(MOST)
            .collect()
    }
}

/// The cover of the thing called `id`, small enough to keep. `None` for a
/// picture that is not one.
#[must_use]
pub fn encode_cover(
    id: &str,
    (width, height): (u32, u32),
    grey: &[u8],
    colour: Option<&[u8]>,
) -> Option<Vec<u8>> {
    let picture = match colour {
        Some(rgb) => Picture::from_rgb(width, height, rgb.to_vec()),
        None => Picture::from_grey(width, height, grey.to_vec()),
    }
    .ok()?;
    let picture = if width > COVER_ACROSS || height > COVER_DOWN {
        // Whichever side is further over decides, so its shape is kept.
        let (across, down) = if u64::from(width) * u64::from(COVER_DOWN)
            > u64::from(height) * u64::from(COVER_ACROSS)
        {
            let down = u64::from(height) * u64::from(COVER_ACROSS) / u64::from(width);
            (COVER_ACROSS, u32::try_from(down).ok()?.max(1))
        } else {
            let across = u64::from(width) * u64::from(COVER_DOWN) / u64::from(height);
            (u32::try_from(across).ok()?.max(1), COVER_DOWN)
        };
        picture.cover(across, down).ok()?
    } else {
        picture
    };
    let name = id.as_bytes();
    let mut out = MAGIC.to_vec();
    out.extend(u16::try_from(name.len()).ok()?.to_le_bytes());
    out.extend(name);
    out.extend(u16::try_from(picture.width()).ok()?.to_le_bytes());
    out.extend(u16::try_from(picture.height()).ok()?.to_le_bytes());
    if let Some(rgb) = picture.colour() {
        out.push(1);
        out.extend(rgb);
    } else {
        out.push(0);
        out.extend(picture.grey());
    }
    Some(out)
}

/// The cover kept in `bytes`, if it is of the thing called `id`.
#[must_use]
pub fn decode_cover(id: &str, bytes: &[u8]) -> Option<Picture> {
    let rest = bytes.strip_prefix(MAGIC)?;
    let (length, rest) = rest.split_first_chunk::<2>()?;
    let length = usize::from(u16::from_le_bytes(*length));
    let name = rest.get(..length)?;
    if name != id.as_bytes() {
        return None;
    }
    let (width, rest) = rest.get(length..)?.split_first_chunk::<2>()?;
    let (height, rest) = rest.split_first_chunk::<2>()?;
    let (width, height) = (
        u32::from(u16::from_le_bytes(*width)),
        u32::from(u16::from_le_bytes(*height)),
    );
    let (colour, pixels) = rest.split_first()?;
    match colour {
        0 => Picture::from_grey(width, height, pixels.to_vec()),
        1 => Picture::from_rgb(width, height, pixels.to_vec()),
        _ => return None,
    }
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn displays_are_bounded_and_only_reveal_one_fixed_record() {
        for id in ["", "..", "../../settings", "x/key", "a.b", "a\\b"] {
            assert_eq!(answered_by(&format!("display-of-{id}")), None);
        }
        assert_eq!(
            answered_by("display-of-new-app"),
            Some(("new-app", DISPLAY.to_owned()))
        );
        let d = HomeDisplay::new("Next\nmove", "White", "").illustrated(|_| {});
        assert_eq!(d.grey.len(), 102_400);
        assert_eq!(HomeDisplay::decode(&d.encode()), Some(d));
        assert!(HomeDisplay::decode(b"ok\nx\n\nshort").is_none());
        assert!(HomeDisplay::decode(b"ok\nx\n").is_none());
    }

    #[test]
    fn only_a_page_in_the_publishing_app_can_be_named() {
        for bad in [
            "",
            "#other",
            "other#open",
            "https://example.org",
            "a_b",
            "a\nb",
            "123456789012345678901234567890123",
        ] {
            let d = HomeDisplay::new("Tasks", "", "").at(bad);
            assert_eq!(d.place(), "home-display");
            assert!(HomeDisplay::decode(format!("Tasks\n\n\n{bad}\n").as_bytes()).is_none());
        }
        let d = HomeDisplay::new("Tasks", "3 open", "").at("task-17");
        assert_eq!(HomeDisplay::decode(&d.encode()), Some(d.clone()));
        let board = d.illustrated(|_| {});
        assert_eq!(HomeDisplay::decode(&board.encode()), Some(board));
        let old = HomeDisplay::decode(b"Chess\nWhite\n\n").unwrap();
        assert_eq!(old.place(), "home-display");
    }

    fn book() -> OnHome {
        OnHome {
            id: "0/frankenstein.epub".into(),
            title: "Frankenstein".into(),
            author: "Mary Shelley".into(),
            state: "Page 187 of 465".into(),
            read: Some(402),
            opened: 1_798_000_000,
        }
    }

    #[test]
    fn a_file_name_joined_with_dashes_reads_as_words_and_a_real_title_is_left_alone() {
        for (name, title) in [
            ("a-string-into-the-sky", "A string into the sky"),
            ("the_raven", "The raven"),
            ("Catch-22", "Catch-22"),
            ("Twenty-one stories", "Twenty-one stories"),
            ("araby", "araby"),
            ("--", "--"),
        ] {
            assert_eq!(readable_title(name), title);
        }
    }

    #[test]
    fn what_an_application_leaves_for_home_is_read_back_as_it_was() {
        let unopened = OnHome {
            title: "Moby-Dick\tor\nThe Whale".into(),
            read: None,
            opened: 0,
            ..book()
        };
        let back = OnHome::decode_all(&OnHome::encode_all(&[book(), unopened]));
        assert_eq!(back[0], book());
        assert_eq!(back[1].title, "Moby-Dick or The Whale");
        assert_eq!(back[1].read, None);
        assert!(OnHome::decode_all(b"half a line\n\n").is_empty());
    }

    #[test]
    fn a_cover_is_kept_no_larger_than_home_shows_it_and_only_for_its_own_book() {
        let rgb = vec![90; 600 * 900 * 3];
        let kept = encode_cover("a", (600, 900), &[], Some(&rgb)).expect("a cover");
        assert!(kept.len() <= 256 * 1024, "{} bytes", kept.len());
        let cover = decode_cover("a", &kept).expect("its own");
        assert_eq!((cover.width(), cover.height()), (COVER_ACROSS, COVER_DOWN));
        assert!(cover.colour().is_some());
        assert!(decode_cover("b", &kept).is_none());
        assert!(decode_cover("a", &kept[..kept.len() - 1]).is_none());
    }

    #[test]
    fn a_newer_cobalt_reads_back_as_it_was_said_and_nonsense_is_nothing() {
        for newer in [
            Newer::Published("0.3.99".into()),
            Newer::Ready("0.4.0".into()),
        ] {
            assert_eq!(Newer::decode(newer.encode().as_bytes()), Some(newer));
        }
        for kept in ["", "ready", "ready ", "soon 1.0"] {
            assert_eq!(Newer::decode(kept.as_bytes()), None, "{kept}");
        }
    }

    #[test]
    fn home_is_answered_from_the_two_applications_that_leave_something_and_no_other() {
        let words = asked("books").expect("Books may");
        assert_eq!(answered_by(&words), Some(("books", WORDS.to_owned())));
        let cover = asked_cover("audiobook", 1).expect("so may Audiobooks");
        assert_eq!(answered_by(&cover), Some(("audiobook", cover_key(1))));
        assert_eq!(asked("chess"), None);
        for own in ["recent", "opened", "home-books-7", "home-booksy", "home"] {
            assert_eq!(answered_by(own), None, "{own}");
        }
    }
}
