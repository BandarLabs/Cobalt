use super::{Cursor, Opener, Piece, Stream, AHEAD_BYTES, BLOCK_BYTES, HELD_BYTES, TRIES};
use crate::{Book, Container};
use kobo_protocol::DeviceError;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use symphonia::core::io::MediaSource;

const ADDRESS: &str = "https://example.com/episodes/17?from=feed";

fn fixture(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join(name);
    std::fs::read(path).expect("a fixture")
}

/// A file on a server. Large ones are made up as they are read.
#[derive(Clone)]
enum File {
    Bytes(Arc<Vec<u8>>),
    /// Uncompressed sound of this many bytes, header included, in which every
    /// sample says where it lies.
    Wave(u64),
}

impl File {
    fn length(&self) -> u64 {
        match self {
            Self::Bytes(bytes) => bytes.len() as u64,
            Self::Wave(length) => *length,
        }
    }

    fn read(&self, at: u64, out: &mut [u8]) -> usize {
        let left = usize::try_from(self.length().saturating_sub(at)).unwrap_or(usize::MAX);
        let take = out.len().min(left);
        match self {
            Self::Bytes(bytes) => {
                let at = usize::try_from(at).expect("a small file");
                out[..take].copy_from_slice(&bytes[at..at + take]);
            }
            Self::Wave(length) => {
                let header = wave_header(*length);
                for (place, byte) in (at..).zip(&mut out[..take]) {
                    *byte = match usize::try_from(place).ok().and_then(|at| header.get(at)) {
                        Some(byte) => *byte,
                        None => wave_byte(place),
                    };
                }
            }
        }
        take
    }
}

/// 48 kHz stereo, whose length in bytes is 192 a millisecond.
fn wave_header(length: u64) -> Vec<u8> {
    let sound = u32::try_from(length - 44).expect("under four gigabytes");
    let mut header = b"RIFF".to_vec();
    header.extend((sound + 36).to_le_bytes());
    header.extend(b"WAVEfmt ");
    header.extend(16_u32.to_le_bytes());
    header.extend(1_u16.to_le_bytes());
    header.extend(2_u16.to_le_bytes());
    header.extend(48_000_u32.to_le_bytes());
    header.extend(192_000_u32.to_le_bytes());
    header.extend(4_u16.to_le_bytes());
    header.extend(16_u16.to_le_bytes());
    header.extend(b"data");
    header.extend(sound.to_le_bytes());
    header
}

fn wave_byte(place: u64) -> u8 {
    let sample = (place - 44) / 2;
    let value = wave_sample(sample).to_le_bytes();
    value[usize::try_from((place - 44) % 2).expect("nought or one")]
}

/// The sample with this number. Neighbours differ, and so do the same places
/// in different seconds.
fn wave_sample(number: u64) -> i16 {
    i16::try_from((number * 31 + number / 96_000) % 20_011).expect("in range") - 10_000
}

/// How a server treats the requests it gets.
#[derive(Clone)]
struct Manners {
    ranges: bool,
    tells_length: bool,
    station: bool,
    content_type: Option<&'static str>,
}

impl Default for Manners {
    fn default() -> Self {
        Self {
            ranges: true,
            tells_length: true,
            station: false,
            content_type: Some("application/octet-stream"),
        }
    }
}

struct Server {
    file: File,
    manners: Manners,
    /// Every address asked for, and from where.
    asked: Mutex<Vec<(String, u64)>>,
    served: AtomicU64,
    /// Nothing beyond this many bytes is handed out for now.
    allowed: AtomicU64,
    /// Bodies break off after this many bytes each, while there are any.
    breaks: Mutex<Vec<u64>>,
    /// The whole network is gone.
    down: AtomicBool,
}

impl Server {
    fn new(file: File, manners: Manners) -> Arc<Self> {
        Arc::new(Self {
            file,
            manners,
            asked: Mutex::new(Vec::new()),
            served: AtomicU64::new(0),
            allowed: AtomicU64::new(u64::MAX),
            breaks: Mutex::new(Vec::new()),
            down: AtomicBool::new(false),
        })
    }

    fn answer(
        self: &Arc<Self>,
        address: &str,
        from: u64,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Piece, DeviceError> {
        self.asked
            .lock()
            .expect("log")
            .push((address.to_owned(), from));
        if self.down.load(Ordering::SeqCst) {
            return Err(DeviceError::Unreachable);
        }
        let start = if self.manners.ranges { from } else { 0 };
        let mut breaks = self.breaks.lock().expect("breaks");
        let left = if breaks.is_empty() {
            u64::MAX
        } else {
            breaks.remove(0)
        };
        Ok(Piece {
            start,
            total: self.manners.tells_length.then(|| self.file.length()),
            ranges: self.manners.ranges,
            endless: self.manners.station,
            content_type: self.manners.content_type.map(str::to_owned),
            address: address.to_owned(),
            body: Box::new(Body {
                server: Arc::clone(self),
                at: start,
                left,
                cancel: Arc::clone(cancel),
            }),
        })
    }

    fn opener(self: &Arc<Self>) -> Opener {
        let server = Arc::clone(self);
        Arc::new(move |address, from, cancel| server.answer(address, from, cancel))
    }

    fn stream(self: &Arc<Self>) -> Arc<Stream> {
        Arc::new(Stream::start(ADDRESS, self.opener()))
    }

    fn starts(&self) -> Vec<u64> {
        self.asked
            .lock()
            .expect("log")
            .iter()
            .map(|(_, from)| *from)
            .collect()
    }

    fn served(&self) -> u64 {
        self.served.load(Ordering::SeqCst)
    }
}

struct Body {
    server: Arc<Server>,
    at: u64,
    left: u64,
    cancel: Arc<AtomicBool>,
}

impl Read for Body {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.server.served() >= self.server.allowed.load(Ordering::SeqCst) {
            if self.cancel.load(Ordering::SeqCst) {
                return Err(io::ErrorKind::ConnectionAborted.into());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        if self.left == 0 || self.server.down.load(Ordering::SeqCst) {
            return Err(io::ErrorKind::ConnectionReset.into());
        }
        let limit = usize::try_from(self.left).unwrap_or(usize::MAX);
        let take = out.len().min(limit).min(4_096);
        let read = self.server.file.read(self.at, &mut out[..take]);
        self.at += read as u64;
        self.left -= read as u64;
        self.server.served.fetch_add(read as u64, Ordering::SeqCst);
        Ok(read)
    }
}

fn open(stream: &Arc<Stream>) -> Book {
    let container = stream.container(ADDRESS).expect("a kind of sound");
    Book::open_stream(stream, container, "Seventeen").expect("opens")
}

fn hear(book: &mut Book, frames: usize) -> Vec<i16> {
    let mut out = Vec::new();
    while out.len() / 2 < frames {
        let sound = book
            .read((frames - out.len() / 2).min(4_096), &mut out)
            .expect("sound");
        if sound.frames == 0 {
            break;
        }
    }
    out
}

fn hear_all(book: &mut Book) -> Vec<i16> {
    hear(book, usize::MAX / 2)
}

fn eventually(condition: impl Fn() -> bool) -> bool {
    let until = Instant::now() + Duration::from_secs(10);
    while !condition() {
        if Instant::now() > until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    true
}

/// What the sound of a made up file is from this many milliseconds on.
fn expected(from_ms: u64, frames: usize) -> Vec<i16> {
    (from_ms * 96..).take(frames * 2).map(wave_sample).collect()
}

/// `mp4` with as much of nothing between its sound and its index as makes the
/// index lie `apart` bytes further back. The places in the index stay true,
/// because the sound is in front of the gap.
fn spread(mp4: &[u8], apart: u32) -> Vec<u8> {
    let index = mp4
        .windows(4)
        .rposition(|part| part == b"moov")
        .expect("an index")
        - 4;
    let mut out = mp4[..index].to_vec();
    out.extend(apart.to_be_bytes());
    out.extend(b"free");
    out.resize(index + apart as usize, 0);
    out.extend(&mp4[index..]);
    out
}

#[test]
fn sound_starts_when_the_first_part_of_a_long_file_has_come() {
    // Three hours, two gigabytes, of which three hundred kilobytes arrive.
    let server = Server::new(File::Wave(2_073_600_044), Manners::default());
    server.allowed.store(300_000, Ordering::SeqCst);
    let mut book = open(&server.stream());
    assert_eq!(book.duration_ms(), 10_800_000);
    assert_eq!(hear(&mut book, 48_000), expected(0, 48_000));
    assert!(server.served() < 340_000, "{}", server.served());
    assert_eq!(server.starts(), [0], "nothing was asked for at the end");
}

#[test]
fn a_stream_holds_a_few_megabytes_however_much_goes_through_it() {
    let server = Server::new(File::Wave(40_000_044), Manners::default());
    let stream = server.stream();
    let mut book = open(&stream);
    let sound = hear_all(&mut book);
    assert_eq!(sound.len(), 20_000_000);
    assert_eq!(sound[19_000_000..], expected(0, 10_000_000)[19_000_000..]);
    assert!(
        stream.most_held() <= HELD_BYTES + BLOCK_BYTES,
        "{}",
        stream.most_held()
    );
    assert_eq!(server.starts(), [0]);
}

#[test]
fn fetching_stops_when_enough_is_at_hand_and_goes_on_when_it_is_used() {
    let server = Server::new(File::Wave(100_000_044), Manners::default());
    let mut book = open(&server.stream());
    hear(&mut book, 4_096);
    assert!(eventually(|| server.served() >= AHEAD_BYTES));
    std::thread::sleep(Duration::from_millis(60));
    let full = server.served();
    assert!(full < AHEAD_BYTES + 200_000, "{full}");
    // A little is used and nothing happens; then a good part, and it does.
    hear(&mut book, 24_000);
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(server.served(), full);
    hear(&mut book, 240_000);
    // It may have been fetched as soon as half a megabyte was used, or later.
    assert!(eventually(|| server.served() > full + 400_000));
}

#[test]
fn going_to_another_place_asks_for_the_sound_from_there() {
    let server = Server::new(File::Wave(500_000_044), Manners::default());
    server.allowed.store(400_000, Ordering::SeqCst);
    let mut book = open(&server.stream());
    hear(&mut book, 4_096);
    server.allowed.store(700_000, Ordering::SeqCst);
    book.seek(2_000_016).expect("seeks");
    assert_eq!(hear(&mut book, 9_600), expected(2_000_016, 9_600));
    assert_eq!(server.starts(), [0, 2_000_016 * 192 + 44]);
    assert!(server.served() < 800_000, "{}", server.served());
}

#[test]
fn going_back_half_a_minute_asks_nobody() {
    // A megabyte is kept, which here is a little more than five seconds.
    let server = Server::new(File::Wave(100_000_044), Manners::default());
    let mut book = open(&server.stream());
    hear(&mut book, 48_000 * 40);
    book.seek(36_000).expect("seeks");
    assert_eq!(hear(&mut book, 9_600), expected(36_000, 9_600));
    assert_eq!(server.starts(), [0]);
}

#[test]
fn a_file_with_its_index_at_the_end_is_opened_through_its_end() {
    let whole = fixture("chapters.m4b");
    let mut local = Book::open_bytes(whole.clone(), "chapters.m4b").expect("opens");
    let file = spread(&whole, 9_000_000);
    let server = Server::new(File::Bytes(Arc::new(file)), Manners::default());
    let stream = server.stream();
    let mut book = open(&stream);
    assert_eq!(book.duration_ms(), local.duration_ms());
    let description = book.description();
    assert_eq!(description.title.as_deref(), Some("The Quiet Shelf"));
    assert_eq!(description.chapters.len(), 3);
    assert_eq!(hear_all(&mut book), hear_all(&mut local));
    let starts = server.starts();
    assert_eq!(starts[0], 0);
    assert!(starts[1] > 8_900_000, "{starts:?}");
    assert!(starts.len() <= 3, "{starts:?}");
    assert!(stream.most_held() <= HELD_BYTES + BLOCK_BYTES);
}

#[test]
fn a_file_with_its_index_at_the_end_plays_from_a_server_without_ranges() {
    let whole = fixture("chapters.m4b");
    let mut local = Book::open_bytes(whole.clone(), "chapters.m4b").expect("opens");
    let server = Server::new(
        File::Bytes(Arc::new(spread(&whole, 9_000_000))),
        Manners {
            ranges: false,
            ..Manners::default()
        },
    );
    let stream = server.stream();
    let mut book = open(&stream);
    assert_eq!(hear_all(&mut book), hear_all(&mut local));
    // Once through to the index, and once more for the sound.
    assert!(server.starts().len() <= 2, "{:?}", server.starts());
    assert!(stream.most_held() <= HELD_BYTES + BLOCK_BYTES);
}

#[test]
fn a_server_without_ranges_is_read_forward_and_asked_again_only_to_go_far_back() {
    let server = Server::new(
        File::Wave(60_000_044),
        Manners {
            ranges: false,
            ..Manners::default()
        },
    );
    let mut book = open(&server.stream());
    assert_eq!(book.duration_ms(), 312_500);
    hear(&mut book, 48_000);
    book.seek(199_992).expect("goes forward");
    assert_eq!(hear(&mut book, 9_600), expected(199_992, 9_600));
    book.seek(195_984).expect("goes back a little");
    assert_eq!(hear(&mut book, 9_600), expected(195_984, 9_600));
    assert_eq!(server.starts().len(), 1, "{:?}", server.starts());
    // Enough is heard here that nothing from the beginning is held any more.
    hear(&mut book, 48_000 * 40);
    book.seek(9_984).expect("goes back far");
    assert_eq!(hear(&mut book, 9_600), expected(9_984, 9_600));
    assert_eq!(server.starts().len(), 2, "{:?}", server.starts());
}

#[test]
fn every_kind_of_file_sounds_the_same_from_the_network() {
    for name in [
        "chapters.mp3",
        "stereo.mp3",
        "chapters.m4b",
        "track-chapters.m4b",
        "vorbis.ogg",
        "opus.opus",
        "lossless.flac",
        "pcm.wav",
    ] {
        for ranges in [true, false] {
            let whole = fixture(name);
            let mut local = Book::open_bytes(whole.clone(), name).expect("opens");
            let server = Server::new(
                File::Bytes(Arc::new(whole)),
                Manners {
                    ranges,
                    ..Manners::default()
                },
            );
            let mut book = open(&server.stream());
            if ranges
                || !matches!(
                    Container::from_name(name),
                    Some(Container::Ogg | Container::Opus)
                )
            {
                assert_eq!(book.duration_ms(), local.duration_ms(), "{name}");
            }
            assert_eq!(hear_all(&mut book), hear_all(&mut local), "{name} {ranges}");
        }
    }
}

#[test]
fn a_file_of_unknown_length_has_no_duration_plays_to_its_end_and_goes_back() {
    let whole = fixture("chapters.mp3");
    let mut local = Book::open_bytes(whole.clone(), "chapters.mp3").expect("opens");
    // The tag that counts the frames goes, as it is missing where sound is
    // made while it is sent.
    let mut untold = whole;
    let tag = untold
        .windows(4)
        .position(|part| part == b"Info")
        .expect("a tag");
    untold[tag..tag + 4].fill(0);
    let server = Server::new(
        File::Bytes(Arc::new(untold)),
        Manners {
            ranges: false,
            tells_length: false,
            ..Manners::default()
        },
    );
    // Once the whole of it has come its length is known after all.
    server.allowed.store(8_000, Ordering::SeqCst);
    let stream = server.stream();
    let mut book = open(&stream);
    assert_eq!(book.duration_ms(), 0);
    assert!(!stream.endless());
    server.allowed.store(u64::MAX, Ordering::SeqCst);
    let sound = hear_all(&mut book);
    assert!(sound.len() >= hear_all(&mut local).len(), "{}", sound.len());
    // Without the tag the silence that pads the ends is heard as well.
    let length = local.duration_ms();
    let end = book.position_ms();
    assert!((length..length + 200).contains(&end), "{end} of {length}");
    book.seek(2_000).expect("counts from the beginning");
    let at = book.position_ms();
    assert!((1_900..=2_000).contains(&at), "{at}");
}

/// Sound of a station: frames of MP3 without any tag, over and over.
fn station(times: usize) -> Vec<u8> {
    let whole = fixture("stereo.mp3");
    let tag = whole
        .windows(4)
        .position(|part| part == b"Info")
        .expect("a tag");
    let first = (tag..whole.len())
        .find(|at| whole[*at] == 0xff && whole[at + 1] & 0xe0 == 0xe0)
        .expect("a frame");
    whole[first..].repeat(times)
}

#[test]
fn a_station_that_begins_with_the_tag_of_a_song_plays_on_after_that_song() {
    let song = fixture("stereo.mp3");
    let length = Book::open_bytes(song.clone(), "stereo.mp3")
        .expect("opens")
        .duration_ms();
    let server = Server::new(
        File::Bytes(Arc::new(song.repeat(20))),
        Manners {
            ranges: false,
            tells_length: false,
            station: true,
            ..Manners::default()
        },
    );
    let mut book = open(&server.stream());
    assert_eq!(book.duration_ms(), 0);
    hear(&mut book, 48_000 * 20);
    assert!(book.position_ms() > length * 4, "{}", book.position_ms());
}

#[test]
fn a_station_plays_on_past_a_lost_connection_and_never_ends() {
    let file = station(40);
    let mut local = Book::open_bytes(file.clone(), "station.mp3").expect("opens");
    let once = hear_all(&mut local).len();
    let server = Server::new(
        File::Bytes(Arc::new(file)),
        Manners {
            ranges: false,
            tells_length: false,
            station: true,
            content_type: Some("audio/mpeg"),
        },
    );
    let stream = server.stream();
    let mut book = open(&stream);
    assert_eq!(book.duration_ms(), 0);
    assert!(stream.endless());
    assert!(!stream.reader().is_seekable());
    // Its server hangs up at the end of what it has and is asked again, so
    // more is heard than there is in it.
    let mut heard = 0;
    while heard < once + 480_000 {
        assert_eq!(hear(&mut book, 4_096).len(), 8_192);
        heard += 8_192;
    }
    assert!(server.starts().len() >= 2);
}

#[test]
fn a_connection_lost_in_the_middle_is_picked_up_where_it_broke() {
    let server = Server::new(File::Wave(3_000_044), Manners::default());
    *server.breaks.lock().expect("breaks") = vec![700_000, 500_000];
    let mut book = open(&server.stream());
    assert_eq!(hear_all(&mut book), expected(0, 750_000));
    assert_eq!(server.starts(), [0, 700_000, 1_200_000]);
}

#[test]
fn a_lost_connection_to_a_server_without_ranges_is_read_up_to_where_it_broke() {
    for tells_length in [true, false] {
        let server = Server::new(
            File::Wave(3_000_044),
            Manners {
                ranges: false,
                tells_length,
                ..Manners::default()
            },
        );
        *server.breaks.lock().expect("breaks") = vec![700_000];
        let mut book = open(&server.stream());
        assert_eq!(hear_all(&mut book), expected(0, 750_000));
        assert_eq!(server.starts().len(), 2);
    }
}

#[test]
fn an_address_that_expired_is_asked_for_again_from_the_first() {
    let server = Server::new(File::Wave(3_000_044), Manners::default());
    *server.breaks.lock().expect("breaks") = vec![400_000, 400_000];
    let expired = Arc::new(AtomicBool::new(false));
    let inner = Arc::clone(&server);
    let gone = Arc::clone(&expired);
    let opener: Opener = Arc::new(move |address, from, cancel| {
        let first = address == ADDRESS;
        if !first && gone.load(Ordering::SeqCst) {
            inner
                .asked
                .lock()
                .expect("log")
                .push((address.to_owned(), from));
            return Err(DeviceError::Authentication);
        }
        let mut piece = inner.answer(address, from, cancel)?;
        // The second connection is the last this address is good for.
        gone.store(from > 0 && !first, Ordering::SeqCst);
        piece.address = "https://cdn.example.com/signed".to_owned();
        Ok(piece)
    });
    let stream = Arc::new(Stream::start(ADDRESS, opener));
    let mut book = open(&stream);
    assert_eq!(hear_all(&mut book), expected(0, 750_000));
    let asked = server.asked.lock().expect("log").clone();
    let signed = "https://cdn.example.com/signed".to_owned();
    assert_eq!(
        asked,
        [
            (ADDRESS.to_owned(), 0),
            (signed.clone(), 400_000),
            (signed, 800_000),
            (ADDRESS.to_owned(), 800_000),
        ]
    );
}

#[test]
fn a_network_that_stays_away_is_an_error_only_after_what_is_held_was_heard() {
    let server = Server::new(File::Wave(30_000_044), Manners::default());
    server.allowed.store(400_000, Ordering::SeqCst);
    let stream = server.stream();
    let mut book = open(&stream);
    assert!(eventually(|| server.served() >= 400_000));
    server.down.store(true, Ordering::SeqCst);
    server.allowed.store(u64::MAX, Ordering::SeqCst);
    assert_eq!(hear(&mut book, 90_000), expected(0, 90_000));
    assert_eq!(stream.trouble(), None);
    let mut rest = Vec::new();
    while book
        .read(4_096, &mut rest)
        .is_ok_and(|sound| sound.frames > 0)
    {}
    assert_eq!(stream.trouble(), Some(DeviceError::Unreachable));
    assert!(server.starts().len() >= 5, "{:?}", server.starts());
}

#[test]
fn another_file_at_the_same_address_is_noticed() {
    let server = Server::new(File::Wave(3_000_044), Manners::default());
    *server.breaks.lock().expect("breaks") = vec![400_000];
    let longer = Server::new(File::Wave(4_000_044), Manners::default());
    let opener: Opener = Arc::new(move |address, from, cancel| {
        if from == 0 {
            server.answer(address, from, cancel)
        } else {
            longer.answer(address, from, cancel)
        }
    });
    let stream = Arc::new(Stream::start(ADDRESS, opener));
    let mut book = open(&stream);
    let mut out = Vec::new();
    while book
        .read(4_096, &mut out)
        .is_ok_and(|sound| sound.frames > 0)
    {}
    assert!(stream.replaced());
    assert!(out.len() / 2 <= 100_000);
}

#[test]
fn what_an_address_does_not_have_is_said_at_once() {
    let opener: Opener = Arc::new(|_, _, _| Err(DeviceError::NotFound));
    let stream = Stream::start(ADDRESS, opener);
    assert_eq!(stream.container(ADDRESS), Err(DeviceError::NotFound));
}

#[test]
fn the_kind_is_told_by_the_bytes_then_the_server_then_the_address() {
    let kind = |bytes: &[u8], content_type, address| {
        let server = Server::new(
            File::Bytes(Arc::new(bytes.to_vec())),
            Manners {
                content_type,
                ..Manners::default()
            },
        );
        Stream::start(address, server.opener()).container(address)
    };
    let nothing = [0; 100];
    let named = "https://example.com/a.flac?x=1.mp3";
    assert_eq!(
        kind(&fixture("vorbis.ogg"), Some("audio/mpeg"), named),
        Ok(Container::Ogg)
    );
    assert_eq!(
        kind(&fixture("opus.opus"), None, named),
        Ok(Container::Opus)
    );
    assert_eq!(
        kind(&nothing, Some("audio/mpeg; charset=x"), named),
        Ok(Container::Mp3)
    );
    assert_eq!(
        kind(&nothing, Some("application/octet-stream"), named),
        Ok(Container::Flac)
    );
    assert_eq!(
        kind(b"<!doctype html><title>Sign in", Some("text/html"), ADDRESS),
        Err(DeviceError::InvalidInput)
    );
}

#[test]
fn a_read_that_waits_for_the_network_ends_when_it_is_wanted_elsewhere() {
    let server = Server::new(File::Wave(3_000_044), Manners::default());
    server.allowed.store(1, Ordering::SeqCst);
    let stream = server.stream();
    let control = stream.control();
    let mut reader: Cursor = stream.reader();
    let waiting = std::thread::spawn(move || {
        let read = reader
            .seek(SeekFrom::Start(1_000_000))
            .and_then(|_| reader.read(&mut [0; 16]));
        (reader, read)
    });
    std::thread::sleep(Duration::from_millis(30));
    control.interrupt();
    let (mut reader, read) = waiting.join().expect("ends");
    assert!(read.is_err());
    control.carry_on();
    server.allowed.store(u64::MAX, Ordering::SeqCst);
    assert!(reader.read(&mut [0; 16]).is_ok());
    control.close();
    assert!(reader.read(&mut [0; 16]).is_err());
}

#[test]
fn replaying_the_same_prefix_does_not_buy_another_retry() {
    let server = Server::new(
        File::Wave(100_044),
        Manners {
            ranges: false,
            ..Manners::default()
        },
    );
    // After the last break the server would deliver the whole file. The
    // reader should have given up by then, having made no progress.
    *server.breaks.lock().expect("breaks") = vec![16_384; TRIES as usize + 1];
    let stream = server.stream();
    let mut bytes = Vec::new();
    assert!(stream.reader().read_to_end(&mut bytes).is_err());
    assert_eq!(bytes.len(), 16_384);
    assert_eq!(stream.trouble(), Some(DeviceError::Unreachable));
    assert_eq!(server.starts().len(), TRIES as usize);
}
