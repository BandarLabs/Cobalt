//! The printing protocol's messages: reading what a sender asks and writing
//! what the reader answers.
//!
//! A message is a short binary header, then groups of named attributes, then
//! an end mark, and after that, for a print, the document itself. Only the
//! header and the attributes are handled here. The document is left in the
//! stream for whoever reads pictures out of it, so a document of any length
//! is never held in memory as a message.
//!
//! Everything read is bounded. A sender names its own lengths, and a reader
//! with a few hundred megabytes for everything cannot take a sender's word
//! for how much to allocate.

use std::io::{self, Read};

/// The most bytes of attributes one request may carry. A real request is a
/// few hundred; this leaves room for a sender that lists every option it
/// knows and none for one that means harm.
pub const MAX_ATTRIBUTE_BYTES: usize = 64 * 1024;
/// The most attribute values one request may carry.
const MAX_VALUES: usize = 1024;

/// The groups an attribute can belong to.
pub const OPERATION: u8 = 0x01;
pub const JOB: u8 = 0x02;
const END: u8 = 0x03;
pub const PRINTER: u8 = 0x04;
pub const UNSUPPORTED: u8 = 0x05;

const TAG_NO_VALUE: u8 = 0x13;
const TAG_INTEGER: u8 = 0x21;
const TAG_BOOLEAN: u8 = 0x22;
const TAG_ENUM: u8 = 0x23;
const TAG_RESOLUTION: u8 = 0x32;
const TAG_RANGE: u8 = 0x33;
const TAG_COLLECTION: u8 = 0x34;
const TAG_END_COLLECTION: u8 = 0x37;
const TAG_TEXT: u8 = 0x41;
const TAG_NAME: u8 = 0x42;
const TAG_KEYWORD: u8 = 0x44;
const TAG_URI: u8 = 0x45;
const TAG_CHARSET: u8 = 0x47;
const TAG_LANGUAGE: u8 = 0x48;
const TAG_MIME: u8 = 0x49;
const TAG_MEMBER_NAME: u8 = 0x4a;

/// What a sender can ask for.
pub mod operation {
    pub const PRINT_JOB: u16 = 0x0002;
    pub const VALIDATE_JOB: u16 = 0x0004;
    pub const CREATE_JOB: u16 = 0x0005;
    pub const SEND_DOCUMENT: u16 = 0x0006;
    pub const CANCEL_JOB: u16 = 0x0008;
    pub const GET_JOB_ATTRIBUTES: u16 = 0x0009;
    pub const GET_JOBS: u16 = 0x000a;
    pub const GET_PRINTER_ATTRIBUTES: u16 = 0x000b;
    pub const CANCEL_MY_JOBS: u16 = 0x0039;
    pub const CLOSE_JOB: u16 = 0x003b;
}

/// How a request went.
pub mod status {
    pub const OK: u16 = 0x0000;
    pub const BAD_REQUEST: u16 = 0x0400;
    pub const FORBIDDEN: u16 = 0x0401;
    pub const NOT_POSSIBLE: u16 = 0x0404;
    pub const NOT_FOUND: u16 = 0x0406;
    pub const FORMAT_NOT_SUPPORTED: u16 = 0x040a;
    pub const COMPRESSION_NOT_SUPPORTED: u16 = 0x040f;
    pub const DOCUMENT_FORMAT_ERROR: u16 = 0x0411;
    pub const INTERNAL_ERROR: u16 = 0x0500;
    pub const OPERATION_NOT_SUPPORTED: u16 = 0x0501;
    pub const VERSION_NOT_SUPPORTED: u16 = 0x0503;
    pub const BUSY: u16 = 0x0507;
}

/// One attribute of a request, with every value it was given.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Attribute {
    pub group: u8,
    pub name: String,
    /// Each value as its kind and its bytes, as they came.
    pub values: Vec<(u8, Vec<u8>)>,
}

/// What a sender asked, without the document that may follow it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Request {
    pub version: (u8, u8),
    pub operation: u16,
    pub id: u32,
    pub attributes: Vec<Attribute>,
}

/// Why a request could not be read.
#[derive(Debug)]
pub enum Malformed {
    /// The stream ended or failed before the end mark.
    Stream(io::Error),
    /// The bytes are not a request, or one larger than this will read.
    Shape(&'static str),
}

impl From<io::Error> for Malformed {
    fn from(error: io::Error) -> Self {
        Self::Stream(error)
    }
}

/// A reader that refuses to go past a budget of bytes.
struct Counted<'a, R> {
    stream: &'a mut R,
    left: usize,
}

impl<R: Read> Counted<'_, R> {
    fn take(&mut self, length: usize) -> Result<Vec<u8>, Malformed> {
        if length > self.left {
            return Err(Malformed::Shape("more attributes than a request may carry"));
        }
        self.left -= length;
        let mut bytes = vec![0; length];
        self.stream.read_exact(&mut bytes)?;
        Ok(bytes)
    }

    fn byte(&mut self) -> Result<u8, Malformed> {
        Ok(self.take(1)?[0])
    }

    fn length(&mut self) -> Result<usize, Malformed> {
        let bytes = self.take(2)?;
        Ok(usize::from(u16::from_be_bytes([bytes[0], bytes[1]])))
    }
}

impl Request {
    /// Reads a request's header and attributes from `stream`, stopping at
    /// the end mark so the document, if there is one, is what comes next.
    ///
    /// # Errors
    ///
    /// When the stream ends early, or what it carries is not a request this
    /// will hold: too many attributes, or a value before any group.
    pub fn read(stream: &mut impl Read) -> Result<Self, Malformed> {
        let mut input = Counted {
            stream,
            left: MAX_ATTRIBUTE_BYTES,
        };
        let header = input.take(8)?;
        let mut request = Self {
            version: (header[0], header[1]),
            operation: u16::from_be_bytes([header[2], header[3]]),
            id: u32::from_be_bytes([header[4], header[5], header[6], header[7]]),
            attributes: Vec::new(),
        };
        let mut group = None;
        let mut values = 0;
        loop {
            let tag = input.byte()?;
            if tag == END {
                return Ok(request);
            }
            // Tags below sixteen open a group; everything else is a value.
            if tag < 0x10 {
                group = Some(tag);
                continue;
            }
            let Some(group) = group else {
                return Err(Malformed::Shape("a value before any group"));
            };
            let name_length = input.length()?;
            let name = input.take(name_length)?;
            let value_length = input.length()?;
            let value = input.take(value_length)?;
            values += 1;
            if values > MAX_VALUES {
                return Err(Malformed::Shape("more values than a request may carry"));
            }
            if name.is_empty() {
                // One more value of the attribute before it. Members of a
                // collection arrive this way too, and land on the attribute
                // that opened the collection, which is as much of a
                // collection as anything here reads.
                if let Some(last) = request.attributes.last_mut() {
                    last.values.push((tag, value));
                }
            } else {
                request.attributes.push(Attribute {
                    group,
                    name: String::from_utf8_lossy(&name).into_owned(),
                    values: vec![(tag, value)],
                });
            }
        }
    }

    fn first(&self, name: &str) -> Option<&(u8, Vec<u8>)> {
        self.attributes
            .iter()
            .find(|attribute| attribute.name == name)
            .and_then(|attribute| attribute.values.first())
    }

    /// The first value of `name` as text, whatever kind of text it is.
    #[must_use]
    pub fn text(&self, name: &str) -> Option<String> {
        self.first(name)
            .map(|(_, bytes)| String::from_utf8_lossy(bytes).into_owned())
    }

    /// The first value of `name` as a whole number.
    #[must_use]
    pub fn integer(&self, name: &str) -> Option<i32> {
        let (tag, bytes) = self.first(name)?;
        let bytes: [u8; 4] = bytes.as_slice().try_into().ok()?;
        matches!(*tag, TAG_INTEGER | TAG_ENUM).then(|| i32::from_be_bytes(bytes))
    }

    /// The first value of `name` as a yes or no.
    #[must_use]
    pub fn boolean(&self, name: &str) -> Option<bool> {
        let (tag, bytes) = self.first(name)?;
        (*tag == TAG_BOOLEAN && bytes.len() == 1).then(|| bytes[0] != 0)
    }

    /// Every value of `name` as text.
    #[must_use]
    pub fn texts(&self, name: &str) -> Vec<String> {
        self.attributes
            .iter()
            .find(|attribute| attribute.name == name)
            .map(|attribute| {
                attribute
                    .values
                    .iter()
                    .map(|(_, bytes)| String::from_utf8_lossy(bytes).into_owned())
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// One value of an attribute in an answer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Value {
    Integer(i32),
    Boolean(bool),
    Enum(i32),
    Keyword(String),
    Text(String),
    Name(String),
    Uri(String),
    Charset(String),
    Language(String),
    Mime(String),
    /// Dots per inch across and down.
    Resolution(i32, i32),
    Range(i32, i32),
    /// A value made of named members, each with one or more values.
    Collection(Vec<(String, Vec<Value>)>),
    /// The attribute is known and has nothing to say yet, such as when a
    /// job that has not finished was finished.
    NoValue,
}

impl Value {
    #[must_use]
    pub fn keyword(word: &str) -> Self {
        Self::Keyword(word.to_owned())
    }

    #[must_use]
    pub fn text(words: &str) -> Self {
        Self::Text(words.to_owned())
    }

    const fn tag(&self) -> u8 {
        match self {
            Self::Integer(_) => TAG_INTEGER,
            Self::Boolean(_) => TAG_BOOLEAN,
            Self::Enum(_) => TAG_ENUM,
            Self::Keyword(_) => TAG_KEYWORD,
            Self::Text(_) => TAG_TEXT,
            Self::Name(_) => TAG_NAME,
            Self::Uri(_) => TAG_URI,
            Self::Charset(_) => TAG_CHARSET,
            Self::Language(_) => TAG_LANGUAGE,
            Self::Mime(_) => TAG_MIME,
            Self::Resolution(..) => TAG_RESOLUTION,
            Self::Range(..) => TAG_RANGE,
            Self::Collection(_) => TAG_COLLECTION,
            Self::NoValue => TAG_NO_VALUE,
        }
    }

    fn bytes(&self) -> Vec<u8> {
        match self {
            Self::Integer(number) | Self::Enum(number) => number.to_be_bytes().to_vec(),
            Self::Boolean(yes) => vec![u8::from(*yes)],
            Self::Keyword(text)
            | Self::Text(text)
            | Self::Name(text)
            | Self::Uri(text)
            | Self::Charset(text)
            | Self::Language(text)
            | Self::Mime(text) => clipped(text).to_vec(),
            Self::Resolution(across, down) => {
                let mut bytes = across.to_be_bytes().to_vec();
                bytes.extend_from_slice(&down.to_be_bytes());
                // Three says the two numbers are per inch.
                bytes.push(3);
                bytes
            }
            Self::Range(low, high) => {
                let mut bytes = low.to_be_bytes().to_vec();
                bytes.extend_from_slice(&high.to_be_bytes());
                bytes
            }
            Self::Collection(_) | Self::NoValue => Vec::new(),
        }
    }
}

/// Text cut to the most one value holds here, on a character boundary. The
/// wire allows more for some kinds, but nothing the reader says is longer,
/// and a name a sender supplied must not make an answer that cannot be sent.
fn clipped(text: &str) -> &[u8] {
    const MOST: usize = 1023;
    let mut end = text.len().min(MOST);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text.as_bytes()[..end]
}

/// An answer being written.
#[derive(Debug)]
pub struct Response {
    bytes: Vec<u8>,
}

impl Response {
    /// An answer to request `id` saying how it went, opened with the two
    /// attributes every answer starts with.
    #[must_use]
    pub fn new(version: (u8, u8), status: u16, id: u32) -> Self {
        let mut bytes = vec![version.0, version.1];
        bytes.extend_from_slice(&status.to_be_bytes());
        bytes.extend_from_slice(&id.to_be_bytes());
        let mut response = Self { bytes };
        response.group(OPERATION);
        response.set("attributes-charset", &[Value::Charset("utf-8".to_owned())]);
        response.set(
            "attributes-natural-language",
            &[Value::Language("en".to_owned())],
        );
        response
    }

    /// Opens a group. Attributes set after this belong to it.
    pub fn group(&mut self, group: u8) {
        self.bytes.push(group);
    }

    /// Sets an attribute to one or more values. With no values nothing is
    /// written, since an attribute cannot be sent without one.
    pub fn set(&mut self, name: &str, values: &[Value]) {
        for (place, value) in values.iter().enumerate() {
            self.value(if place == 0 { name } else { "" }, value);
        }
    }

    fn value(&mut self, name: &str, value: &Value) {
        self.field(value.tag(), name.as_bytes(), &value.bytes());
        if let Value::Collection(members) = value {
            for (member, values) in members {
                self.field(TAG_MEMBER_NAME, b"", member.as_bytes());
                for value in values {
                    self.value("", value);
                }
            }
            self.field(TAG_END_COLLECTION, b"", b"");
        }
    }

    fn field(&mut self, tag: u8, name: &[u8], value: &[u8]) {
        self.bytes.push(tag);
        for part in [name, value] {
            self.bytes
                .extend_from_slice(&u16::try_from(part.len()).unwrap_or(u16::MAX).to_be_bytes());
            self.bytes.extend_from_slice(part);
        }
    }

    /// The finished answer.
    #[must_use]
    pub fn finish(mut self) -> Vec<u8> {
        self.bytes.push(END);
        self.bytes
    }
}

#[cfg(test)]
#[path = "ipp_tests.rs"]
mod tests;
