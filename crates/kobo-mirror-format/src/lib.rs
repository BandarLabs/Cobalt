//! How a page crosses from a computer's screen to Mirror on the reader.
//!
//! One run of bytes: four that say what this is, the length of a header, the
//! header as JSON, and then the page itself, which is a book or a picture.
//! The header is separate from the body because most of what changes on a
//! screen is not the page. Scrolling changes the place in it, and a reader
//! that holds the page already is sent the header alone.
//!
//! Three programs agree on this: whatever watches the screen writes it, the
//! helper on the computer keeps the newest one, and Mirror reads it.

use kobo_json::{ObjectBuilder, Value};

/// What opens every page, so nothing else is ever mistaken for one.
pub const MAGIC: &[u8; 4] = b"CBM1";

/// The largest page, in bytes, header and all.
///
/// The runtime hands an application at most four megabytes from one request.
/// A page past that would cross the network whole and then be refused, so it
/// is refused on the computer, where it can be made smaller.
pub const MOST_BYTES: usize = 4 * 1024 * 1024;

/// The largest header. A title, an address and a place are a few hundred
/// bytes; the rest of the allowance is for a long address and a desktop with
/// many windows.
const MOST_HEADER: usize = 32 * 1024;

/// The most sections of a desktop a reader is offered.
///
/// They are listed under the picture, and a list of more than this is a list
/// somebody has to read before they can read anything.
pub const MOST_SECTIONS: usize = 8;

/// The key, in Mirror's own store, that holds the computer's address and
/// pairing code.
pub const PAIRED_KEY: &str = "paired";

/// How a page is shown.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Kind {
    /// An EPUB, turned page by page.
    #[default]
    Book,
    /// A PNG of the computer's desktop, with sections to choose from.
    Desktop,
    /// A PNG of something with no text to be found in it, filling the panel.
    Picture,
}

impl Kind {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Book => "book",
            Self::Desktop => "desktop",
            Self::Picture => "picture",
        }
    }

    fn named(word: &str) -> Option<Self> {
        [Self::Book, Self::Desktop, Self::Picture]
            .into_iter()
            .find(|kind| kind.word() == word)
    }
}

/// A part of the desktop worth reading, which can be chosen from the reader.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Section {
    /// How the computer knows it. Sent back as it came.
    pub id: String,
    pub title: String,
    /// The program it is in.
    pub source: String,
    /// Where it is in the picture, in ten-thousandths of its width and
    /// height, as left, top, width and height.
    pub area: [u32; 4],
}

/// Everything about a page except the page.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Header {
    /// Names these bytes. The same page scrolled has the same id.
    pub id: String,
    /// Names what is being read, whatever its bytes. A page sent again with
    /// its pictures has a new id and the same key, and the reader keeps its
    /// place by the key.
    pub key: String,
    pub title: String,
    /// The program or the site it came from.
    pub source: String,
    pub kind: Kind,
    /// The words at the top of the computer's own view, for opening the page
    /// where the owner is in it. Empty when they are at its start.
    pub place: String,
    pub sections: Vec<Section>,
}

impl Header {
    #[must_use]
    pub fn to_value(&self) -> Value {
        let mut object = ObjectBuilder::new()
            .set("id", self.id.as_str())
            .set("key", self.key.as_str())
            .set("title", self.title.as_str())
            .set("source", self.source.as_str())
            .set("kind", self.kind.word())
            .set("place", self.place.as_str());
        if !self.sections.is_empty() {
            let sections = self.sections.iter().take(MOST_SECTIONS).map(|section| {
                let [left, top, width, height] = section.area;
                ObjectBuilder::new()
                    .set("id", section.id.as_str())
                    .set("title", section.title.as_str())
                    .set("source", section.source.as_str())
                    .set("left", left)
                    .set("top", top)
                    .set("width", width)
                    .set("height", height)
                    .build()
            });
            object = object.set("sections", Value::Array(sections.collect()));
        }
        object.build()
    }

    /// The header in `value`, or nothing when it names no page or a kind of
    /// page this version cannot show.
    #[must_use]
    pub fn from_value(value: &Value) -> Option<Self> {
        let word = |name: &str| {
            value
                .get(name)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let id = word("id");
        if id.is_empty() {
            return None;
        }
        let key = Some(word("key")).filter(|key| !key.is_empty());
        Some(Self {
            key: key.unwrap_or_else(|| id.clone()),
            id,
            title: word("title"),
            source: word("source"),
            kind: Kind::named(&word("kind"))?,
            place: word("place"),
            sections: value
                .get("sections")
                .and_then(Value::as_array)
                .unwrap_or_default()
                .iter()
                .filter_map(section)
                .take(MOST_SECTIONS)
                .collect(),
        })
    }
}

fn section(value: &Value) -> Option<Section> {
    let word = |name: &str| value.get(name).and_then(Value::as_str).map(str::to_owned);
    let part = |name: &str| {
        value
            .get(name)
            .and_then(Value::as_i64)
            .and_then(|part| u32::try_from(part).ok())
            .filter(|part| *part <= 10_000)
    };
    let area = [part("left")?, part("top")?, part("width")?, part("height")?];
    let inside = area[0] + area[2] <= 10_000 && area[1] + area[3] <= 10_000;
    Some(Section {
        id: word("id").filter(|id| !id.is_empty())?,
        title: word("title")?,
        source: word("source").unwrap_or_default(),
        area,
    })
    .filter(|_| inside)
}

/// Something done on the reader that is the computer's to act on.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Wish {
    /// A section of the desktop, by the name the computer gave it, chosen from
    /// the picture with this id.
    Read { page: String, section: String },
    /// A link in the page with this key, to be opened over there.
    Visit { key: String, address: String },
    /// Back to the page with this key, from one a link led to.
    Return { key: String },
    /// The page with this key, put among the owner's books.
    Keep { key: String },
}

impl Wish {
    #[must_use]
    pub fn to_value(&self) -> Value {
        let to = |what: &str| ObjectBuilder::new().set("do", what);
        match self {
            Self::Read { page, section } => to("read")
                .set("page", page.as_str())
                .set("section", section.as_str()),
            Self::Visit { key, address } => to("visit")
                .set("key", key.as_str())
                .set("address", address.as_str()),
            Self::Return { key } => to("return").set("key", key.as_str()),
            Self::Keep { key } => to("keep").set("key", key.as_str()),
        }
        .build()
    }

    /// The wish in `value`, or nothing when a part of it is missing or it is
    /// one this version does not know.
    #[must_use]
    pub fn from_value(value: &Value) -> Option<Self> {
        let part = |name: &str| {
            let part = value.get(name).and_then(Value::as_str);
            part.filter(|part| !part.is_empty()).map(str::to_owned)
        };
        match part("do")?.as_str() {
            "read" => Some(Self::Read {
                page: part("page")?,
                section: part("section")?,
            }),
            "visit" => Some(Self::Visit {
                key: part("key")?,
                address: part("address")?,
            }),
            "return" => Some(Self::Return { key: part("key")? }),
            "keep" => Some(Self::Keep { key: part("key")? }),
            _ => None,
        }
    }
}

/// Whether anything on the computer is there to do what is asked of it. A
/// page put up by one command has nothing behind it once that has ended.
#[must_use]
pub fn is_heard(bytes: &[u8]) -> bool {
    let heard = split(bytes).and_then(|(envelope, _)| envelope.get("heard")?.as_bool());
    heard == Some(true)
}

/// Something the computer has to say about what it was asked, in the answer's
/// own words, when there is anything.
#[must_use]
pub fn word(bytes: &[u8]) -> Option<String> {
    let (envelope, _) = split(bytes)?;
    let word = envelope.get("word")?.as_str()?;
    (!word.is_empty()).then(|| word.to_owned())
}

/// What the helper answers the reader with.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Answer<'a> {
    /// Nothing changed while the reader waited.
    Same,
    /// The computer is showing nothing.
    Nothing,
    /// The page in front, whole.
    Whole(Header, &'a [u8]),
    /// The page the reader holds, somewhere else in it.
    Moved(Header),
}

/// The count of changes and the answer in `bytes`, or nothing when they are
/// not one.
#[must_use]
pub fn answer(bytes: &[u8]) -> Option<(u64, Answer<'_>)> {
    let (envelope, body) = split(bytes)?;
    let sequence = envelope.get("seq")?.as_str()?.parse().ok()?;
    let said = |name: &str| envelope.get(name).and_then(Value::as_bool) == Some(true);
    let answer = if said("same") {
        Answer::Same
    } else if said("nothing") {
        Answer::Nothing
    } else {
        let header = Header::from_value(envelope.get("page")?)?;
        if said("whole") {
            Answer::Whole(header, body)
        } else {
            Answer::Moved(header)
        }
    };
    Some((sequence, answer))
}

/// A header and what follows it, as one run of bytes.
#[must_use]
pub fn join(header: &Value, body: &[u8]) -> Vec<u8> {
    let header = header.to_json();
    let mut bytes = Vec::with_capacity(MAGIC.len() + 4 + header.len() + body.len());
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(
        &u32::try_from(header.len())
            .unwrap_or(u32::MAX)
            .to_le_bytes(),
    );
    bytes.extend_from_slice(header.as_bytes());
    bytes.extend_from_slice(body);
    bytes
}

/// The header and body in `bytes`, or nothing when they are not a page.
#[must_use]
pub fn split(bytes: &[u8]) -> Option<(Value, &[u8])> {
    let rest = bytes.strip_prefix(MAGIC)?;
    let (length, rest) = rest.split_at_checked(4)?;
    let length = usize::try_from(u32::from_le_bytes(length.try_into().ok()?)).ok()?;
    if length > MOST_HEADER {
        return None;
    }
    let (header, body) = rest.split_at_checked(length)?;
    let header = kobo_json::parse(std::str::from_utf8(header).ok()?).ok()?;
    Some((header, body))
}

#[cfg(test)]
mod tests {
    use super::{answer, is_heard, join, split, word, Answer, Header, Kind, Section, Wish};
    use kobo_json::ObjectBuilder;

    fn desktop() -> Header {
        Header {
            id: "desk-1".into(),
            key: "desk".into(),
            title: "Desktop".into(),
            source: String::new(),
            kind: Kind::Desktop,
            place: String::new(),
            sections: vec![Section {
                id: "window-4".into(),
                title: "Common kingfisher".into(),
                source: "Safari".into(),
                area: [0, 500, 5_000, 9_500],
            }],
        }
    }

    #[test]
    fn a_header_comes_back_as_it_was_written() {
        let header = desktop();
        assert_eq!(Header::from_value(&header.to_value()), Some(header));
    }

    #[test]
    fn a_page_comes_back_with_its_body_untouched() {
        let bytes = join(&desktop().to_value(), b"\x89PNG and the rest");
        let (header, body) = split(&bytes).expect("a page");
        assert_eq!(Header::from_value(&header), Some(desktop()));
        assert_eq!(body, b"\x89PNG and the rest");
    }

    #[test]
    fn a_kind_of_page_from_a_later_version_is_not_guessed_at() {
        let later = ObjectBuilder::new()
            .set("id", "x")
            .set("kind", "film")
            .build();
        assert_eq!(Header::from_value(&later), None);
    }

    #[test]
    fn a_section_that_runs_off_the_picture_is_left_out() {
        let mut header = desktop();
        header.sections[0].area = [6_000, 0, 5_000, 1_000];
        let read = Header::from_value(&header.to_value()).expect("a header");
        assert!(read.sections.is_empty());
    }

    #[test]
    fn what_the_helper_says_is_read_as_one_of_four_things() {
        let page = desktop();
        let envelope = |build: ObjectBuilder| join(&build.set("seq", "7").build(), b"body");
        let whole = envelope(
            ObjectBuilder::new()
                .set("whole", true)
                .set("page", page.to_value()),
        );
        assert_eq!(
            answer(&whole),
            Some((7, Answer::Whole(page.clone(), b"body")))
        );
        let moved = envelope(
            ObjectBuilder::new()
                .set("whole", false)
                .set("page", page.to_value()),
        );
        assert_eq!(answer(&moved), Some((7, Answer::Moved(page))));
        let same = envelope(ObjectBuilder::new().set("same", true));
        assert_eq!(answer(&same), Some((7, Answer::Same)));
        let nothing = envelope(ObjectBuilder::new().set("nothing", true));
        assert_eq!(answer(&nothing), Some((7, Answer::Nothing)));
    }

    #[test]
    fn a_wish_comes_back_as_it_was_written_and_half_of_one_is_none() {
        let key = || "https://example.org/".to_owned();
        let wishes = [
            Wish::Read {
                page: "desk-1".into(),
                section: "window-4".into(),
            },
            Wish::Visit {
                key: key(),
                address: "https://example.org/next?page=2#top".into(),
            },
            Wish::Return { key: key() },
            Wish::Keep { key: key() },
        ];
        for wish in wishes {
            assert_eq!(Wish::from_value(&wish.to_value()), Some(wish));
        }
        let half = ObjectBuilder::new()
            .set("do", "visit")
            .set("key", "x")
            .build();
        assert_eq!(Wish::from_value(&half), None);
    }

    #[test]
    fn a_word_from_the_computer_comes_beside_the_page_and_not_instead_of_it() {
        let envelope = ObjectBuilder::new().set("seq", "8").set("same", true);
        let bytes = join(&envelope.set("word", "Saved.").build(), &[]);
        assert_eq!(word(&bytes).as_deref(), Some("Saved."));
        assert_eq!(answer(&bytes), Some((8, Answer::Same)));
        assert_eq!(word(b"<html>"), None);
        assert!(!is_heard(&bytes));
        let envelope = ObjectBuilder::new().set("seq", "8").set("heard", true);
        assert!(is_heard(&join(&envelope.build(), &[])));
    }

    #[test]
    fn bytes_that_are_not_a_page_are_refused() {
        for bytes in [
            &b""[..],
            b"CBM1",
            b"CBM1\xff\xff\xff\xff",
            b"<html>",
            b"CBM1\x02\0\0\0{",
        ] {
            assert_eq!(split(bytes), None);
        }
    }
}
