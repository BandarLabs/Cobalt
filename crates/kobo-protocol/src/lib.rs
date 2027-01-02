#![forbid(unsafe_code)]

//! Versioned, bounded wire format used between Kobo applications and hosts.

use std::fmt;
use std::io::{self, Read, Write};

use kobo_ui::{
    Accent, ActionId, BannerLevel, BarAction, BarStyle, BottomAction, Caret, Cell, ControlState,
    FieldKind, FontHandle, Freeform, Glyph, LandscapeTurn, NavBar, Node, NodeId, Orientation,
    PageTurns, Percent, PictureFormat, PictureHandle, Row, RowLead, RowState, Screen, Space,
    TerminalColour, TerminalLook, TerminalRun, TerminalStyle, TextScale, Tile, TilePicture,
    TileShape, TileState, TopBar, TransferFailure, MAX_BAR_ACTIONS, MAX_TERMINAL_COLUMNS,
    MAX_TERMINAL_ROWS, MIN_NAV_DESTINATIONS,
};
use std::cmp::min;

pub const MAGIC: [u8; 4] = *b"KOBO";
/// The newest wire version emitted by this runtime.
///
/// The decoder accepts every version in [`ACCEPTED_VERSIONS`], which reaches
/// back to [`DICTIONARY_VERSION`] so that applications already installed from
/// the Store keep working when the platform under them is updated. Every other
/// version is refused rather than reinterpreted.
///
/// Went to 3 when a grid cell gained an optional glyph. That is a change to
/// the payload of an existing tag rather than a new tag, so an old runtime
/// would have read the flag byte as the next cell's action. The version byte
/// exists precisely so it declines the frame instead.
///
/// Went to 4 when the Bluetooth result gained `restart_on_exit`, for the same
/// reason: a trailing byte on an existing tag, which an old application would
/// have left in the buffer.
///
/// Went to 5 when a row gained an optional overflow action. Same shape again:
/// a flag byte inside the repeated part of tag 14, which an old runtime would
/// have read as the next row's action.
///
/// Went to 6 for the runtime-owned app catalog and app transaction requests,
/// whose new result variant carries a bounded list of application metadata.
///
/// Went to 7 when `Fetch` gained `headers`, the same trailing count-and-pairs
/// shape `Post` already carried. An old runtime reading a new frame would have
/// read the header count as the first byte of the next message.
///
/// Went to 8 when `Fetch` gained a credential, and when a refusal to
/// authenticate became an answer of its own rather than being reported as a
/// missing page. Both are tags an older runtime has no reading for, and the
/// credential sits ahead of the header count, so a frame it did not expect
/// would have been misread from that point on rather than refused. Version 9
/// adds bounded rich EPUB text and runtime-held publisher-font handles.
/// Version 10 adds exact text-hold coordinates and typed offline dictionary
/// requests/results. Version 11 adds the identity request and its result,
/// both tags an older side has no reading for. Update-channel requests were
/// later added on new tags without changing the shapes of existing frames.
/// Version 12 adds the explicit rate-limit task error and its retry delay.
/// Version 12 adds Folio tile values, card tiles, section links and page rails.
/// Version 13 adds persistent selected state to grid cells. Its runtime retains
/// a version-12 reader so already installed Folio applications keep working.
/// Version 14 adds the bounded board viewport on a new node tag. Versions
/// 10, 11, 12 and 13 remain readable; board nodes require version 14.
/// Version 14 also adds generation-scoped suspend barriers on new message tags.
/// Its beta numbered-grid tag 33 carries corner clue numbers; tag 15 stays byte-compatible.
/// Beta tag 34 adds bounded pencil-puzzle marks and orthogonal strokes.
/// Beta task tag 4 adds explicit PUT/PATCH updates; older task tags are unchanged.
/// Version 16 adds the controls the runtime draws, on node tags 35 to 39 and on
/// bytes after everything tags 11, 14 and 24 already carried; see
/// [`CONTROLS_VERSION`]. Version 15 remains readable and is written exactly as
/// it was.
/// Version 17 adds the screen's accent, one byte after everything a screen
/// already carried; see [`ACCENT_VERSION`]. Version 16 remains readable and is
/// written exactly as it was. Version 17 is also the quiet type and spacing,
/// and the command role of a quoted paragraph; see [`QUIET_TYPE_VERSION`].
/// Version 21 lets a held word be drawn out across more words, reports the
/// run on a new message tag, and gives a highlighted run one more byte for
/// the colour of its wash; see [`SWEEP_VERSION`]. Version 20 remains readable
/// and is written exactly as it was. Version 23 changes no byte: a book page
/// is set with wider margins; see [`BOOK_MARGIN_VERSION`].
///
/// A colour picture travels the same way: a grey picture still uses the tags it
/// always did, byte for byte, and a colour one uses tags of its own that an
/// older runtime refuses rather than misreads.
/// The protocol a screen must be encoded at to carry an auto-hiding top
/// bar. Additive: every earlier version simply never sends the byte.
/// The protocol that introduced suspend handshakes and server accounts,
/// and the newest one published applications were built against. Kept in
/// the accepted set by name now that it is no longer the current version.
pub const SUSPEND_VERSION: u8 = 14;

/// The protocol a picture must be encoded at to say it is the page rather
/// than something on it. Additive in the same way, and in the same version.
pub const PICTURE_BLEED_VERSION: u8 = 15;

pub const AUTO_HIDDEN_TOP_BAR_VERSION: u8 = 15;

/// The protocol a screen must be encoded at to carry the runtime-drawn
/// controls: toggles, checked rows, the selection bar, option lists, field
/// labels and kinds, banner actions, row buttons and badges, codes and step
/// indicators.
///
/// Each arrives on a tag or a trailing byte that an older runtime has no
/// reading for, so an application built against an earlier protocol cannot
/// send one, and a frame at an earlier protocol that names one is refused
/// rather than drawn as something else. Every node an older protocol could
/// already carry is encoded at that protocol exactly as it was.
pub const CONTROLS_VERSION: u8 = 16;

/// The protocol an application must speak to ask the runtime for typed text,
/// with [`DeviceRequest::TypeText`], and to be answered with
/// [`DeviceResult::Text`].
///
/// Both travel on tags an older runtime has no reading for, so a frame naming
/// either at an earlier protocol is refused rather than misread.
pub const TEXT_ENTRY_VERSION: u8 = 16;

/// The protocol a screen must be encoded at to name its application's colour,
/// [`kobo_ui::Accent`].
///
/// One byte at the very end of the screen, after the overlay, so a version-16
/// reader stops exactly where it always did and a version-17 reader finds it
/// where nothing else could be. Zero means no accent, and is what every
/// screen encoded at an earlier protocol is read as. A value this runtime has
/// no accent for is also read as none, rather than refused, because grey is
/// the right rendering of every accent and an application should not fail to
/// open over the colour of its bar.
pub const ACCENT_VERSION: u8 = 17;

/// The protocol whose screens are laid out in [`kobo_ui::Typography::Quiet`],
/// and may set a quoted paragraph as a command for the owner to type.
///
/// Not a byte on the wire but a promise about measurement: an application at
/// this version fitted its text to the quiet sizes and spacing, and one at an
/// earlier version fitted it to Folio's. The runtime lays each frame out in
/// the edition its version names, so neither is drawn in type it was not
/// measured in. A command role sent at an earlier version is read as a plain
/// quotation, which is how those runtimes drew it.
pub const QUIET_TYPE_VERSION: u8 = 17;

/// The protocol an application must speak to list the audiobooks on the
/// reader, play one from that list, read what it says about itself and
/// change its speed: [`DeviceRequest::ListAudio`], a library
/// [`AudioSource`], [`DeviceRequest::ReadAudioDetail`] and
/// [`DeviceRequest::SetAudioSpeed`], answered with
/// [`DeviceResult::AudioLibrary`] and [`DeviceResult::AudioDetail`].
///
/// All of them travel on tags an older runtime has no reading for, so an
/// older runtime refuses the frame rather than misreading it, and the
/// version itself did not move: the Store floors an application that
/// declares `audio` at the first release carrying them, which is the
/// change that matters to an owner.
pub const AUDIOBOOK_VERSION: u8 = 17;

/// The protocol a grid cell must be encoded at to carry a
/// [`kobo_ui::CellTone`], the three marks a word game prints on its tiles.
///
/// The tone travels in the upper bits of the byte that already says whether
/// a cell is selected, so a cell without one is encoded exactly as it always
/// was. A runtime released before tones existed reads that byte as a flag and
/// refuses any other value, which is the right failure: the screen is refused
/// rather than drawn with every tile alike. As with the audiobook messages,
/// the version itself did not move, and an application that marks its tiles
/// names the first release that draws them as its minimum.
pub const CELL_TONE_VERSION: u8 = 17;

/// The protocol whose screens are laid out in [`kobo_ui::Typography::Fine`]:
/// emphasis in prose is measured and set in the reading face's own italic.
///
/// Like [`QUIET_TYPE_VERSION`], a promise about measurement rather than a
/// byte on the wire. An application at an earlier version measured its
/// emphasis upright, so the runtime keeps leaning the upright letters for it
/// instead of drawing a narrower italic into lines it did not fit.
pub const FINE_TYPE_VERSION: u8 = 18;

/// The protocol whose frames may name the application marks: the glyphs,
/// such as [`Glyph::Dice`] and [`Glyph::Map`], that let every application
/// on the launcher wear a picture of its own.
///
/// They travel on glyph bytes an older runtime has no reading for, and an
/// older runtime refuses a whole frame over one byte it cannot read rather
/// than drawing a blank. So a frame encoded at an earlier protocol carries,
/// in place of each mark, the glyph the application wore before the mark
/// existed, and a frame at an earlier protocol that names one is refused.
pub const APP_MARK_VERSION: u8 = 18;

/// The protocol whose runtime keeps notices: [`Message::Notices`], sent to
/// the launcher, [`Message::OpenDocument`], sent to Books, and [`DeviceRequest::MarkNoticesRead`],
/// [`DeviceRequest::ClearNotices`] and [`DeviceRequest::OpenNotice`], which
/// only the launcher may send. Also the bell, [`Glyph::Bell`], it opens them
/// with.
///
/// All on tags of their own, so the version did not move. The runtime sends
/// the list only to the launcher, which ships with it, and the launcher sends
/// nothing back, nor draws the bell, until a list has arrived: a launcher
/// newer than the runtime it finds itself under, which is what an update
/// applied mid-session leaves behind, never sends a frame that runtime would
/// refuse.
pub const NOTICES_VERSION: u8 = 18;

/// The protocol whose runtime deletes a book or an article for Books,
/// [`DeviceRequest::RemoveDocument`].
///
/// On a tag of its own, as the notices are, so the version did not move.
/// Books ships with the runtime, so the two only disagree between an update
/// applied mid-session and the next start, and Books sends this only from a
/// confirmation the owner tapped, so that window is one tap wide.
///
/// It deleted only articles at first. A runtime from then refuses a book as
/// it refuses a file that is not there, so nothing about the wire changed
/// when books were allowed.
pub const ARTICLES_VERSION: u8 = 18;

/// The protocol whose runtime keeps the time zone the owner picked,
/// [`DeviceRequest::ReadTimeZone`] and [`DeviceRequest::SetTimeZone`].
///
/// On tags of their own, so the version did not move. Settings ships with
/// the runtime and asks only when the owner opens Date and time, so a
/// Settings newer than its runtime, between an update applied mid-session
/// and the next start, is one tap away from a refused frame at most.
pub const TIME_ZONE_VERSION: u8 = 18;

/// The longest time zone name the protocol carries, such as
/// `America/Argentina/Buenos_Aires`.
pub const MAX_TIME_ZONE_LEN: usize = 64;

/// The protocol whose runtime hands over a library document a range at a
/// time, [`DeviceRequest::ReadLibraryRange`], answered with
/// [`DeviceResult::LibraryRange`].
///
/// On tags of their own, so the version did not move. Only an application
/// granted `library` is answered at all, and the one that holds it is Books,
/// which ships with the runtime, so the two only disagree between an update
/// applied mid-session and the next start. That window is wider here than
/// for the time zone, because opening a book is the first thing anybody does
/// in Books, and a runtime from before these tags ends the session of an
/// application that sends one. So Books does not send one on trust: it asks
/// the runtime which release it is, uses ranges only under the release it
/// shipped with, and under any other reads a book whole with
/// [`DeviceRequest::ReadLibrary`], as it always has.
pub const LIBRARY_RANGE_VERSION: u8 = 18;

/// The protocol whose runtime reads and sets the warmth of the front light,
/// [`DeviceRequest::ReadWarmth`] and [`DeviceRequest::SetWarmth`], answered
/// with [`DeviceResult::Warmth`].
///
/// On tags of their own, as the time zone is, so the version did not move.
/// The one application that asks is Settings, which ships with the runtime,
/// so the two only disagree between an update applied mid-session and the
/// next start.
pub const WARMTH_VERSION: u8 = 18;

/// The protocol whose runtime ends the session when Settings asks it to,
/// [`DeviceRequest::ReturnToReader`].
///
/// On a tag of its own, as warmth is, so the version did not move. Settings
/// ships with the runtime and sends it only from the button under a staged
/// update, and a staged update takes over at the next start, so the Settings
/// sending it always runs under the runtime it was built with.
pub const RETURN_TO_READER_VERSION: u8 = 18;

/// The protocol whose frames may mark a checked answer wrong: a crossword
/// square in [`kobo_ui::CellTone::Struck`] and a puzzle digit that is
/// [`kobo_ui::PencilMarkKind::WrongDigit`].
///
/// Each travels in a byte that already existed, as the word-game tones did:
/// the tone in the upper bits of the byte that says whether a cell is
/// selected, and the wrong digit as a third value of the byte that says
/// whether a digit was given. So a frame without one is the bytes it always
/// was. A runtime from before them refuses the value, which is the right
/// failure, since the alternative is a wrong answer drawn as if it were
/// fine. The version did not move, and an application that marks its
/// answers names the first release that draws the mark as its minimum.
pub const STRUCK_MARK_VERSION: u8 = 18;

/// The protocol whose runtime reports the keys of a connected keyboard:
/// [`Message::ListenForKeys`], which an application sends to ask for them,
/// and [`Message::Key`], which the runtime sends back.
///
/// On tags of their own, so the version did not move. The runtime sends a
/// key only to the application in front, and only once that application has
/// asked: one that never asked is never sent a frame it has no reading for,
/// and what is typed for one application is not overheard by another. That
/// is the whole of the permission, and it is the one the keys drawn on the
/// panel already have, so there is no capability to declare.
///
/// A runtime from before these tags ends the session of an application that
/// sends one, so a Store application that listens names the first release
/// carrying them as its minimum.
pub const KEYBOARD_VERSION: u8 = 18;

/// The protocol whose runtime says how the reader is being held:
/// [`Message::WatchOrientation`], which an application sends to ask, and
/// [`Message::Held`], which the runtime sends back, once at the asking and
/// again whenever the reader is turned.
///
/// On tags of their own, so the version did not move, and sent only to an
/// application that asked, for the reason [`KEYBOARD_VERSION`] gives. A
/// Store application that asks names the first release carrying them as its
/// minimum.
pub const HOLD_VERSION: u8 = 18;

/// The protocol whose runtime turns a sideways page whichever way its
/// application asks: [`Message::TurnSideways`].
///
/// On a tag of its own, so the version did not move. A runtime from before
/// it ends the session of an application that sends it, so a Store
/// application that sends it names the first release carrying it as its
/// minimum.
pub const SIDEWAYS_TURN_VERSION: u8 = 18;

/// Version whose bottom band can hold a second control beside the first.
///
/// A flag value of its own, so the version did not move. A runtime from
/// before it refuses the screen of an application that sends it, so a Store
/// application that puts two controls in the band names the first release
/// carrying it as its minimum.
pub const BOTTOM_PAIR_VERSION: u8 = 18;

/// Version whose terminal can be drawn in a look other than paper.
///
/// Carried in the terminal's cursor flag, as values of its own, so the version
/// did not move. A runtime from before it refuses the screen of an application
/// that sends one, so a Store application that offers it names the first
/// release carrying it as its minimum. An older peer is sent paper.
pub const TERMINAL_LOOK_VERSION: u8 = 18;

/// Version whose terminal rows can carry styled runs: colours, bold, dim,
/// underline and inverse.
///
/// Carried as a bit of the terminal's cursor flag, so the version did not
/// move. A runtime from before it refuses the screen of an application that
/// sends styles, so a Store application that does names the first release
/// carrying them as its minimum. An older peer is sent plain rows.
pub const TERMINAL_STYLE_VERSION: u8 = 18;

/// The bit of the terminal's cursor flag that says styled runs follow.
const TERMINAL_STYLED: u8 = 64;

/// The most styled runs one terminal row is sent with: one per column.
const MAX_TERMINAL_RUNS: usize = MAX_TERMINAL_COLUMNS;

fn terminal_colour_len(colour: TerminalColour) -> usize {
    match colour {
        TerminalColour::Default => 1,
        TerminalColour::Indexed(_) => 2,
        TerminalColour::Rgb(_) => 4,
    }
}

fn push_terminal_colour(output: &mut Vec<u8>, colour: TerminalColour) {
    match colour {
        TerminalColour::Default => output.push(0),
        TerminalColour::Indexed(index) => {
            output.push(1);
            output.push(index);
        }
        TerminalColour::Rgb(rgb) => {
            output.push(2);
            output.extend_from_slice(&rgb);
        }
    }
}

fn read_terminal_colour(reader: &mut Reader<'_>) -> Result<TerminalColour, ProtocolError> {
    match reader.u8()? {
        0 => Ok(TerminalColour::Default),
        1 => Ok(TerminalColour::Indexed(reader.u8()?)),
        2 => Ok(TerminalColour::Rgb([
            reader.u8()?,
            reader.u8()?,
            reader.u8()?,
        ])),
        _ => Err(ProtocolError::InvalidValue("terminal colour")),
    }
}

/// Whether any row has a run worth sending.
fn terminal_styled(styles: &[Vec<TerminalRun>]) -> bool {
    styles.iter().any(|row| !row.is_empty())
}

/// The fewest settings a warmth control is reported with: two ends and
/// nothing between.
pub const MIN_WARMTH_STEPS: u8 = 2;

/// The most settings a warmth control is reported with: one for every
/// percentage there is, past which a percentage could no longer name each
/// of them.
pub const MAX_WARMTH_STEPS: u8 = 101;

/// The protocol whose nav bar may be a browser's transport row.
///
/// A bar's style rides in the presence byte: 1 for a bar of destinations, 2 for
/// a bar of verbs, and now 3 for a transport row, which draws each destination
/// as its mark in an equal slot. A reader older than this refuses a 3 with an
/// invalid-value error at the point it reads it, rather than carrying a bar it
/// cannot draw or failing somewhere later with the frame half-read.
pub const BROWSER_BAR_VERSION: u8 = 19;

/// Bit one of the hold flag carries two opt-in zoom actions. Screens
/// without gestures keep the original flag and length on every version.
pub const PINCH_VERSION: u8 = 19;

/// Page requests sent only to a runtime with a PDF worker.
pub const PDF_VERSION: u8 = 20;

/// The protocol in which a held word can be drawn out into a run of words,
/// and a highlight can name its colour.
///
/// Three things, which are one feature. Bit two of the hold flag says a
/// screen's holds may be swept; a screen that leaves it clear keeps the flag
/// it always had, and an older runtime refuses the bit where it reads it
/// rather than leaving a finger's drag unanswered. [`Message::TextSweep`]
/// tells the application which words were swept, on a tag of its own that a
/// runtime sends only to a screen that asked. And bit seven of a run's style
/// byte, which was the byte's last, says one more byte follows naming the
/// accent whose wash the highlight is drawn in; a run without a colour is
/// written exactly as it was.
///
/// Bits four and five of a paragraph's alignment byte choose how its lines
/// break (see [`kobo_ui::Wrapping`]). Bit six marks a paragraph that continues
/// on the next page. A reading flag of two selects the narrower EPUB margins.
/// Earlier versions keep their original alignment byte and reading flag.
pub const SWEEP_VERSION: u8 = 21;
/// A rectangle in PDF page coordinates, independent of output resolution.
pub const PDF_REGION_VERSION: u8 = 22;
/// Rich runs can select an embedded face, small capitals and fixed pitch.
pub const BOOK_TYPE_VERSION: u8 = 22;
/// The protocol whose screens are laid out in [`kobo_ui::Typography::Bound`],
/// with wider margins beside a page of a book.
///
/// Like [`FINE_TYPE_VERSION`], a promise about measurement and not a byte on
/// the wire. An application at an earlier version broke its books into pages
/// at the narrower margin, and set wider they would lose their last lines.
pub const BOOK_MARGIN_VERSION: u8 = 23;
/// First protocol that can say how much of an application has arrived and
/// stop it: [`DeviceRequest::ReadAppInstall`],
/// [`DeviceRequest::StopAppInstall`] and [`DeviceResult::AppInstall`].
pub const APP_PROGRESS_VERSION: u8 = 23;
/// First protocol whose [`Message::Welcome`] says whether sound can be played.
pub const PLAYS_AUDIO_VERSION: u8 = 23;
pub const VERSION: u8 = 23;
/// Version introducing server-bound account records.
pub const SERVER_ACCOUNT_VERSION: u8 = 14;
/// Beta wire version introducing explicit update tasks.
pub const UPDATE_TASK_VERSION: u8 = 14;
/// Version with persistent selected grid cells, retained for installed apps.
pub const SELECTED_GRID_VERSION: u8 = 13;
mod board;
pub mod channel;
pub mod durability;
mod keys;
mod notices;
pub mod packed;
mod pencil;
pub mod printed;
pub mod sockets;

pub use keys::{Key, KeyModifiers, KeyPress};

pub use notices::{
    Notice, NoticeList, NoticeTarget, MAX_NOTICES, MAX_NOTICE_DETAIL_LEN, MAX_NOTICE_HEADING_LEN,
    MAX_NOTICE_TITLE_LEN,
};

/// Opt-in simulator callback boundary carried in an ordinary debug log frame.
/// It does not add a wire tag or authorize any runtime operation.
pub const SIM_CALLBACK_COMPLETE: &str = "cobalt.sim.callback.complete.v1";

/// Folio's tile, section, and page-rail protocol.
pub const FOLIO_VERSION: u8 = 12;
/// The last pre-Folio protocol, retained so installed applications keep
/// working.
pub const LEGACY_VERSION: u8 = 11;
/// The oldest protocol the runtime still speaks.
///
/// Version 11 only added the identity request and its result, on tags of
/// their own, and changed the shape of no existing frame. A version-10
/// application never sends either, and the runtime sends the result only in
/// answer to the request, so its frames read and are answered exactly as a
/// version-11 application's are. Refusing it left Store applications built
/// for it unable to open after a platform update, with nothing on screen to
/// say why.
pub const DICTIONARY_VERSION: u8 = 10;
/// The protocols that predate Folio and share its legacy wire layout, so
/// tests can hold every pre-Folio gate for each of them.
#[cfg(test)]
const PRE_FOLIO_VERSIONS: [u8; 2] = [DICTIONARY_VERSION, LEGACY_VERSION];

/// Every protocol the runtime reads and answers in.
///
/// An application keeps the version it was built with for as long as it is
/// installed, so a version leaves this list only when no published
/// application can still be speaking it. A test holds it to the release
/// registry's `tools/protocol-minimums.json`, so removing one is a visible
/// decision rather than a side effect.
pub const ACCEPTED_VERSIONS: [u8; 14] = [
    DICTIONARY_VERSION,
    LEGACY_VERSION,
    FOLIO_VERSION,
    SELECTED_GRID_VERSION,
    SUSPEND_VERSION,
    // Fifteen and sixteen, each named by what it added now that it is no
    // longer the newest.
    PICTURE_BLEED_VERSION,
    CONTROLS_VERSION,
    QUIET_TYPE_VERSION,
    // Keep older installed applications working across runtime updates.
    TERMINAL_STYLE_VERSION,
    PINCH_VERSION,
    PDF_VERSION,
    SWEEP_VERSION,
    BOOK_TYPE_VERSION,
    VERSION,
];

/// Whether `version` is one the runtime reads and answers in.
#[must_use]
pub fn accepted_version(version: u8) -> bool {
    ACCEPTED_VERSIONS.contains(&version)
}
pub const HEADER_LEN: usize = 14;
/// The largest single frame either side will read.
///
/// Was one megabyte until narrated audio began arriving as task replies: a
/// minute of 128 kbps MP3 is about a megabyte on its own, and a frame budget
/// the same size as the payload it carries leaves no room for the envelope.
/// Eight megabytes bounds a runaway peer just as well and costs nothing when
/// frames stay small, which every frame except an audio reply does.
pub const MAX_FRAME_LEN: usize = 8 * 1_048_576;
/// The largest decoded picture accepted from one application, in bytes.
///
/// Four Clara panels is the same bound used by `kobo-image`: enough headroom
/// for a high-resolution source while remaining below the per-app cache. A
/// bound on bytes rather than pixels, so a colour picture, at three bytes a
/// pixel, fits a third as many of them; one Clara panel of colour fits.
pub const MAX_PICTURE_BYTES: usize = 4 * 1072 * 1448;
/// Largest picture sent as one legacy `PutPicture` frame.
pub const MAX_INLINE_PICTURE_BYTES: usize = 768 * 1024;
/// Largest piece of a chunked upload. Small enough to bound transient copies
/// while still moving a full panel in a handful of local-socket writes.
pub const MAX_PICTURE_CHUNK_BYTES: usize = 256 * 1024;
/// Largest embedded outline font one application may hand to the runtime.
pub const MAX_FONT_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_STRING_LEN: usize = 16_384;
pub const MAX_NODES: usize = 512;
/// The byte a nav bar sends when no destination is the current one.
///
/// Out of band by construction: the destination count travels in a byte of its
/// own, so a bar with 255 destinations could not name this index anyway, and
/// the panel shows a handful at most.
pub const NAV_SELECTION_NONE: u8 = u8::MAX;
const MAX_DEPTH: usize = 16;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Frame {
    /// The peer protocol selected for this session. Responses use the same
    /// version so an OTA runtime never answers a protocol-11 app in v12.
    pub version: u8,
    pub request_id: u32,
    pub message: Message,
}

/// The longest a URL may be, so a catalog entry cannot be used to blow the
/// frame budget on its own.
pub const MAX_URL_LEN: usize = 2048;

/// The longest address a `Fetch` or a `Post` may go to. An `Update` changes
/// something at an address its author wrote, and keeps to [`MAX_URL_LEN`].
///
/// It was [`MAX_URL_LEN`], and sites that put the names of all their parts in
/// one address go past it: one of the most visited has its main script at an
/// address of 2,809 bytes. Servers take 8 to 16 KB. This is also the longest
/// that any text in a frame may be, so the frame is written as before.
///
/// A runtime from before ends the session at a longer one than
/// [`MAX_URL_LEN`], so an application sends one only where the runtime has
/// offered to take it when it started the application.
pub const MAX_TASK_URL_LEN: usize = 16 * 1024;
const _: () = assert!(MAX_TASK_URL_LEN <= MAX_STRING_LEN);

/// The control header of a `Post` whose body is a request written out in
/// full. It never leaves the reader.
pub const EXCHANGE_HEADER: &str = "x-cobalt-exchange";

/// The control header that says how the body of a request written out in full
/// comes, when it is not the text behind it.
///
/// `packed` says that the text is the body written with [`packed::pack`]. A
/// number says that nothing is behind the request and that a body of so many
/// bytes follows in pieces, each a `Post` with [`PIECE_HEADER`]. It never
/// leaves the reader, and an application uses it only where the runtime has
/// offered to take a body that way when it started the application.
pub const BODY_HEADER: &str = "x-cobalt-body";

/// The control header of a `Post` that carries the next piece of a body, with
/// the number of the task that sends it. Its own body is the piece, written
/// with [`packed::pack`]. It is answered when the runtime wants another one,
/// so there are never more than two of them in the runtime's memory, however
/// slow the radio and however long the body.
pub const PIECE_HEADER: &str = "x-cobalt-piece";

/// The most bytes one such piece may hold. A multiple of seven, which packs
/// without a rest.
pub const MAX_PIECE: usize = 7 * 32 * 1024;

/// The longest body that can be sent in pieces.
pub const MAX_PIECED_BODY: u32 = 16 * 1024 * 1024;

/// Whether a `Post` with these headers carries a request written out in full.
#[must_use]
pub fn is_exchange(headers: &[Header]) -> bool {
    headers
        .iter()
        .any(|header| header.name.eq_ignore_ascii_case(EXCHANGE_HEADER))
}

/// The most a single task may hand back in one frame.
///
/// Half a megabyte, until it met a minute of narrated speech: at 128 kbps
/// that is a megabyte of MP3, delivered as one task reply, and the reply was
/// refused as too large on the very device it was made for. Four megabytes
/// carries the longest part a narration is split into with room to spare,
/// while still refusing a provider that will not stop talking. Anything
/// genuinely bigger than this is a file download, which belongs on disk
/// rather than in memory on a device with this much of it.
pub const MAX_TASK_BYTES_U32: u32 = 4 * 1024 * 1024;

/// The same limit as [`MAX_TASK_BYTES_U32`], in the width Rust indexes with.
/// Declaring the wire width first means the conversion only ever widens.
pub const MAX_TASK_BYTES: usize = MAX_TASK_BYTES_U32 as usize;

/// The most a `Fetch` may hand back that asks for it with
/// [`LARGE_ANSWER_HEADER`].
///
/// Some web pages come as a single script: one of the most visited sites
/// sends 9.6 megabytes in one. An application that reads such pages needs
/// all of it or none.
pub const MAX_LARGE_ANSWER: u32 = 16 * 1024 * 1024;

/// The control header by which a `Fetch`, or a request written out in full,
/// says that whoever asks can take an
/// answer longer than [`MAX_TASK_BYTES`], and wants all of it or none. It
/// never leaves the reader.
///
/// An application built before there were such answers ends its session at one,
/// so the runtime sends none unasked. A runtime from before then refuses the
/// header, so an application asks only where the runtime has offered it when
/// it started the application.
pub const LARGE_ANSWER_HEADER: &str = "x-cobalt-large-answer";

/// How much a `Fetch` with these headers may ask for, or a `Post` for which
/// [`is_exchange`] holds.
#[must_use]
pub fn answer_limit(headers: &[Header]) -> u32 {
    if headers
        .iter()
        .any(|header| header.name.eq_ignore_ascii_case(LARGE_ANSWER_HEADER))
    {
        MAX_LARGE_ANSWER
    } else {
        MAX_TASK_BYTES_U32
    }
}

/// The most an application may send in one request body.
///
/// A body is not a label. It carries a document, a research digest, a batch of
/// items, and it outgrows [`MAX_STRING_LEN`] the first time an application asks
/// a model to work on something it fetched. A task may already hand back
/// [`MAX_TASK_BYTES`], so sending is now bounded the same way receiving is
/// rather than at a fortieth of it.
pub const MAX_POST_BODY_LEN: usize = MAX_TASK_BYTES;

/// The most radios a device scan can report in one answer.
pub const MAX_RADIO_DEVICES: usize = 32;

/// The most applications a catalog may expose in one bounded reply.
pub const MAX_APP_CATALOG_ENTRIES: usize = 128;
/// Stable application identities are deliberately short enough to become
/// filenames without truncation or platform-specific path behavior.
pub const MAX_APP_ID_LEN: usize = 32;
/// Application versions share the signed manifest's bounded version field.
pub const MAX_APP_VERSION_LEN: usize = 64;
/// Capability declarations are drawn as a short list and are also bounded by
/// the complete capability vocabulary.
pub const MAX_APP_CAPABILITIES: usize = 16;
const MAX_APP_LINK_EXPIRES_IN: u32 = 10 * 60;
const MAX_APP_LINK_BROWSERS: u8 = 8;

/// Human-readable radio identifiers are deliberately shorter than an ordinary
/// protocol string. They are drawn on one row and are also accepted from local
/// system tools, so bounding them prevents a broken backend from manufacturing
/// a very large frame.
pub const MAX_RADIO_NAME: usize = 96;

/// The longest a stored key may be.
pub const MAX_STORE_KEY_LEN: usize = 64;

/// The largest value an application may keep under one key.
///
/// Generous for state and far too small for content. That asymmetry is the
/// point: this is where an application keeps what it needs to open in the same
/// place it closed, not where it keeps a library.
pub const MAX_STORE_VALUE: usize = 256 * 1024;

/// The most keys one application may hold.
pub const MAX_STORE_KEYS: usize = 256;

/// The prefix that marks a key as one the runtime may throw away.
///
/// Spelled in the key rather than carried beside it so that it survives every
/// path a key takes: the wire, the filename, and a listing. There is no way to
/// write a cache key and forget it was one.
pub const CACHE_PREFIX: &str = "cache.";

/// How many cache keys one application may hold.
///
/// Counted apart from [`MAX_STORE_KEYS`] and capped apart from it, so that
/// artwork a shelf is holding can never crowd out a reading position. A shelf
/// page of covers is six, so this is forty pages of a library. At 64 a library
/// of more books than that never kept the cover it was about to need: each one
/// it made again, from the whole book, put out another.
pub const MAX_CACHE_KEYS: usize = 256;

/// The most keys one listing may name.
///
/// Every durable key and room for 64 more, which was every cache key when
/// this was settled. An application refuses a longer listing than the one it
/// was built with, so a runtime that keeps more does not name them all.
pub const MAX_LISTED_KEYS: usize = MAX_STORE_KEYS + 64;

/// The most bytes one shelf write or read may carry.
///
/// A book is megabytes and a frame is one, so a blob moves in pieces. This is
/// the piece: large enough that a ten-megabyte book is forty round trips
/// rather than four hundred, and small enough that neither side is ever
/// holding a frame near the limit while it also holds the thing being built.
pub const MAX_SHELF_CHUNK: usize = 256 * 1024;

/// The most bytes one application may keep on the shelf.
pub const MAX_SHELF_BYTES: u64 = 256 * 1024 * 1024;

/// The most blobs one application may keep.
pub const MAX_SHELF_BLOBS: usize = 4_096;
pub const MAX_LOOKUP_WORD_BYTES: usize = 128;
pub const MAX_DICTIONARY_ENTRIES: usize = 8;
pub const MAX_DICTIONARY_DEFINITION_BYTES: usize = 4_096;

/// How much of the card must stay free whatever an application asks for.
///
/// `KoboReader.sqlite` shares this partition, and it is the stock reader's
/// entire library. A database with nowhere to write is a library that comes
/// back empty, and nothing about that failure points at us. Sixty-four
/// megabytes is far more than the database needs to grow into and small enough
/// not to matter on a card measured in gigabytes.
pub const SHELF_RESERVE: u64 = 64 * 1024 * 1024;

/// A handle to work the runtime is carrying out on an application's behalf.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct TaskId(pub u32);

/// The most headers one request may carry, beyond the ones the runtime sets.
pub const MAX_HEADERS: usize = 8;
/// The longest a header name may be.
pub const MAX_HEADER_NAME: usize = 64;
/// The longest a header value may be.
pub const MAX_HEADER_VALUE: usize = 256;

/// The characters RFC 9110 allows in a header name.
const fn is_token_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'!' | b'#'
                | b'$'
                | b'%'
                | b'&'
                | b'\''
                | b'*'
                | b'+'
                | b'-'
                | b'.'
                | b'^'
                | b'_'
                | b'`'
                | b'|'
                | b'~'
        )
}

/// One header an application supplies.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Header {
    pub name: String,
    pub value: String,
}

impl Header {
    #[must_use]
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
        }
    }

    /// Whether this is something an application may legitimately send.
    ///
    /// Names are checked against the token characters HTTP allows and values
    /// against visible ASCII, because a newline in either would let an
    /// application append headers of its own, including the credential header
    /// it is not allowed to see.
    #[must_use]
    pub fn is_well_formed(&self) -> bool {
        !self.name.is_empty()
            && self.name.len() <= MAX_HEADER_NAME
            && self.value.len() <= MAX_HEADER_VALUE
            && self.name.bytes().all(is_token_byte)
            && self
                .value
                .bytes()
                .all(|byte| (0x20..0x7f).contains(&byte) || byte == b'\t')
    }
}

/// Where a credential goes in the request.
///
/// Bearer is not the only convention, and treating it as if it were means every
/// service that uses another one has to be reached through a proxy that does.
/// Anthropic wants `x-api-key` and Google wants `x-goog-api-key`; naming the
/// header is what lets an application talk to either directly.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SecretHeader {
    /// `Authorization: Bearer <value>`.
    Bearer,
    /// A header carrying the value alone, such as `x-api-key`.
    Named(String),
    /// `Authorization: Basic <base64 of the stored value>`.
    ///
    /// The stored value is the whole `user:password` pair, encoded by the
    /// runtime rather than the application, so an application asking for a
    /// gated feed never holds either half. Standard Ebooks wants a donor's
    /// email address as the user and nothing as the password, which is a
    /// perfectly ordinary Basic credential and an unusual-looking secret.
    Basic,
}

/// A credential an application may use and never see.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Credential {
    /// The name of a secret the runtime holds.
    pub secret: String,
    pub header: SecretHeader,
}

/// The network operation for which the runtime is about to resolve a named
/// credential.
///
/// Destination policy needs the method as well as the URL: a read-only client
/// may legitimately GET an item while a POST to that route changes data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CredentialUse {
    Fetch,
    Post,
    Put,
    Patch,
}

/// Explicit HTTP methods for changing an existing resource. A runtime must
/// authorize each method independently from POST before resolving credentials.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UpdateMethod {
    Put,
    Patch,
}

impl Credential {
    /// The usual convention: `Authorization: Bearer <value>`.
    #[must_use]
    pub fn bearer(secret: impl Into<String>) -> Self {
        Self {
            secret: secret.into(),
            header: SecretHeader::Bearer,
        }
    }

    /// The credential a site asks for with `WWW-Authenticate: Basic`.
    #[must_use]
    pub fn basic(secret: impl Into<String>) -> Self {
        Self {
            secret: secret.into(),
            header: SecretHeader::Basic,
        }
    }

    /// A named header, such as `x-api-key` or `x-goog-api-key`.
    #[must_use]
    pub fn in_header(secret: impl Into<String>, header: impl Into<String>) -> Self {
        Self {
            secret: secret.into(),
            header: SecretHeader::Named(header.into()),
        }
    }

    /// The header name this credential will be sent under.
    #[must_use]
    pub fn header_name(&self) -> &str {
        match &self.header {
            SecretHeader::Bearer | SecretHeader::Basic => "Authorization",
            SecretHeader::Named(name) => name,
        }
    }

    #[must_use]
    pub fn is_well_formed(&self) -> bool {
        if self.secret.is_empty() || self.secret.len() > MAX_HEADER_NAME {
            return false;
        }
        match &self.header {
            SecretHeader::Bearer | SecretHeader::Basic => true,
            SecretHeader::Named(name) => {
                !name.is_empty() && name.len() <= MAX_HEADER_NAME && name.bytes().all(is_token_byte)
            }
        }
    }
}

/// Work an application can ask the runtime to perform off the event loop.
///
/// Deliberately a closed set rather than a closure. An application does not get
/// to run arbitrary code on a background thread, because a thread it owns is a
/// thread that can outlive the screen, hold the radio open, or keep the device
/// awake after the reader has walked away.
#[derive(Clone, Eq, PartialEq)]
pub enum Task {
    /// Fetches a URL. The application never opens a socket; the runtime
    /// resolves, connects, enforces TLS, applies the byte ceiling and decides
    /// whether the permission was granted in the first place.
    Fetch {
        url: String,
        /// Where to start reading, as a byte offset.
        ///
        /// A long document is read in pieces rather than refused: the largest
        /// response this transport carries is smaller than a great many of the
        /// books these applications exist to read.
        offset: u32,
        max_bytes: u32,
        /// The credential to attach, or `None`.
        ///
        /// Named, never held: a catalogue behind a subscription is reached by
        /// asking the runtime for "the Standard Ebooks credential", and the
        /// runtime is what knows the address and the password. A feed is a
        /// GET, so a fetch that could not carry one meant a gated catalogue
        /// could be recognised and never opened.
        credential: Option<Credential>,
        /// Headers the request needs that are not secret.
        ///
        /// An OPDS catalogue is JSON to one server and Atom to another at the
        /// same path, and the only way to ask for one over the other is
        /// `Accept`. Bounded and validated exactly like `Post`'s headers, and
        /// for the same reason the runtime, not the application, turns
        /// `offset` into the `Range` header: an application that could set
        /// `Range` itself could read past the piece the byte ceiling allowed.
        headers: Vec<Header>,
    },
    /// Sends a body to a URL. The application supplies the body and, when the
    /// request needs a credential, the *name* of one, never its value. The
    /// runtime looks the named secret up and attaches it, so an API key is
    /// never in an application's memory, its logs or its crash dump.
    Post {
        url: String,
        body: String,
        content_type: String,
        /// The credential to attach, or `None`.
        credential: Option<Credential>,
        /// Headers the request needs that are not secret.
        ///
        /// Some APIs are unusable without one: Anthropic refuses any request
        /// that does not carry `anthropic-version`. Bounded and validated, and
        /// the headers the runtime owns cannot be set here.
        headers: Vec<Header>,
        max_bytes: u32,
    },
    /// Updates a resource using PUT or PATCH. The runtime sends the request
    /// once, without following redirects or replaying uncertain delivery.
    /// The application must reconcile server state before retrying a change.
    Update {
        method: UpdateMethod,
        url: String,
        body: String,
        content_type: String,
        credential: Option<Credential>,
        headers: Vec<Header>,
        max_bytes: u32,
    },
    /// One PDF crop from a library ID or a published app shelf key.
    /// Pane zero fits the whole page. Panes 1–4 follow the two columns.
    PdfPage {
        id: String,
        shelf: bool,
        page: u32,
        width: u16,
        height: u16,
        pane: u8,
        colour: bool,
    },
    /// Render a rectangle directly from the source. Edges are left, top,
    /// right, bottom in ten-thousandths of the visible page, from top left.
    PdfRegion {
        id: String,
        shelf: bool,
        page: u32,
        width: u16,
        height: u16,
        edges: [u16; 4],
        colour: bool,
    },
    /// Reads a file from the application's own directory.
    ReadFile { path: String },
    /// Waits, without holding a wake lock.
    Sleep { seconds: u32 },
}

/// Says what kind of task it is and where it goes, and only how much it sends.
/// The body of one may carry the cookies of a site, and its headers whatever
/// an application put in them.
impl std::fmt::Debug for Task {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = match self {
            Self::Fetch { .. } => "Fetch",
            Self::Post { .. } => "Post",
            Self::Update { .. } => "Update",
            Self::PdfRegion { .. } => "PdfRegion",
            Self::PdfPage { id, page, pane, .. } => {
                return formatter
                    .debug_struct("PdfPage")
                    .field("id", id)
                    .field("page", page)
                    .field("pane", pane)
                    .finish_non_exhaustive()
            }
            Self::ReadFile { path } => {
                return formatter
                    .debug_struct("ReadFile")
                    .field("path", path)
                    .finish()
            }
            Self::Sleep { seconds } => {
                return formatter
                    .debug_struct("Sleep")
                    .field("seconds", seconds)
                    .finish()
            }
        };
        let (headers, body) = match self {
            Self::Post { headers, body, .. } | Self::Update { headers, body, .. } => {
                (headers.len(), body.len())
            }
            Self::Fetch { headers, .. } => (headers.len(), 0),
            _ => (0, 0),
        };
        formatter
            .debug_struct(kind)
            .field("url", &self.url().unwrap_or_default())
            .field("headers", &headers)
            .field("body", &body)
            .finish_non_exhaustive()
    }
}

impl Task {
    /// The longest answer this task may ask for.
    #[must_use]
    pub fn answer_limit(&self) -> u32 {
        match self {
            Self::Fetch { headers, .. } => answer_limit(headers),
            Self::Post { headers, .. } if is_exchange(headers) => answer_limit(headers),
            _ => MAX_TASK_BYTES_U32,
        }
    }

    /// The address this task goes to, if it goes to one.
    #[must_use]
    pub fn url(&self) -> Option<&str> {
        match self {
            Self::Fetch { url, .. } | Self::Post { url, .. } | Self::Update { url, .. } => {
                Some(url)
            }
            Self::PdfPage { .. }
            | Self::PdfRegion { .. }
            | Self::ReadFile { .. }
            | Self::Sleep { .. } => None,
        }
    }

    /// Whether this task fits on the wire.
    ///
    /// Asked before a task is handed over rather than discovered by the
    /// encoder, so an application that assembles an over-large request can be
    /// told about it on screen instead of ending mid-frame. A runtime may take
    /// less than the wire does: see [`MAX_TASK_URL_LEN`].
    #[must_use]
    pub fn is_sendable(&self) -> bool {
        match self {
            Self::Fetch {
                url,
                credential,
                headers,
                ..
            } => {
                url.len() <= MAX_TASK_URL_LEN
                    && headers.len() <= MAX_HEADERS
                    && headers.iter().all(Header::is_well_formed)
                    && credential.as_ref().is_none_or(Credential::is_well_formed)
            }
            Self::Post {
                url,
                body,
                content_type,
                credential,
                headers,
                ..
            }
            | Self::Update {
                url,
                body,
                content_type,
                credential,
                headers,
                ..
            } => {
                let limit = if matches!(self, Self::Post { .. }) {
                    MAX_TASK_URL_LEN
                } else {
                    MAX_URL_LEN
                };
                url.len() <= limit
                    && body.len() <= MAX_POST_BODY_LEN
                    && content_type.len() <= MAX_STRING_LEN
                    && headers.len() <= MAX_HEADERS
                    && headers.iter().all(Header::is_well_formed)
                    && credential.as_ref().is_none_or(Credential::is_well_formed)
            }
            Self::PdfPage {
                id,
                shelf,
                page,
                width,
                height,
                colour,
                ..
            }
            | Self::PdfRegion {
                id,
                shelf,
                page,
                width,
                height,
                colour,
                ..
            } => {
                let valid_area = match self {
                    Self::PdfPage { pane, .. } => *pane <= 4,
                    Self::PdfRegion {
                        edges: [x, y, right, bottom],
                        ..
                    } => x < right && y < bottom && *right <= 10_000 && *bottom <= 10_000,
                    _ => false,
                };
                (if *shelf {
                    is_valid_key(id)
                } else {
                    valid_library_id(id)
                }) && id.to_ascii_lowercase().ends_with(".pdf")
                    && *page < 1_000_000
                    && valid_area
                    && (1..=4096).contains(width)
                    && (1..=4096).contains(height)
                    && u32::from(*width) * u32::from(*height) * if *colour { 3 } else { 1 }
                        <= MAX_TASK_BYTES_U32 - 16
            }
            Self::ReadFile { path } => path.len() <= MAX_STRING_LEN,
            Self::Sleep { .. } => true,
        }
    }
}

/// How a task ended.
#[derive(Clone, Eq, PartialEq)]
pub enum TaskOutcome {
    Completed(Vec<u8>),
    Failed(TaskError),
    /// The application asked for this through `Context::cancel`.
    Cancelled,
}

/// Says how long an answer is, and not what is in it. One may carry the
/// cookies of a site, and those must not end up in a log.
impl std::fmt::Debug for TaskOutcome {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Completed(bytes) => write!(formatter, "Completed({} bytes)", bytes.len()),
            Self::Failed(error) => formatter.debug_tuple("Failed").field(error).finish(),
            Self::Cancelled => formatter.write_str("Cancelled"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TaskError {
    /// The application does not hold the capability the task requires.
    Denied,
    /// The task named a credential this reader has no key for.
    ///
    /// Separate from [`TaskError::Denied`] because the application is not at
    /// fault and nothing it can do will fix it. It asked for the right key by
    /// the right name and was allowed to; the key is simply not on the device
    /// yet. The answer is to install one, which is a thing the person holding
    /// the reader does once, not a thing the code retries.
    ///
    /// Kept apart from the capability refusal so that the two do not share a
    /// sentence. "The application does not hold this permission" is actively
    /// misleading when the truth is that a file is missing.
    NoCredential,
    /// This reader has no network at all.
    ///
    /// Separate from [`TaskError::Unreachable`] because the two need opposite
    /// things from the person holding the reader. This one is answered by
    /// joining Wi-Fi, and no amount of retrying will help until they do.
    /// Deciding between them is the daemon's job: it is the only layer that
    /// runs outside the sandbox and can see whether the device has a route.
    Offline,
    /// The reader has a network, but this host did not answer usefully.
    ///
    /// A refused connection, a name that does not resolve while other names
    /// do, a handshake that fails, or a reply that is not HTTP. Worth
    /// retrying, and worth reporting as the host's problem rather than the
    /// reader's.
    Unreachable,
    /// The response exceeded the ceiling the task itself declared.
    TooLarge,
    TimedOut,
    NotFound,
    /// The host will not answer without a credential, or not with the one it
    /// was given.
    ///
    /// Kept apart from [`TaskError::NotFound`], which is where every refusal
    /// used to land, because the two ask opposite things of the person holding
    /// the reader. A book that is not there is the end of it; a feed that
    /// wants a subscription is something they can go and get. Standard Ebooks
    /// answers its catalogue this way for anyone who has not donated, and
    /// "not found" was both wrong and unactionable.
    ///
    /// Kept apart from [`TaskError::NoCredential`] as well: that one is the
    /// device having no key, this one is the host refusing the request.
    Unauthorized,
    /// The host asked this client to wait before trying again.
    ///
    /// The value is the bounded `Retry-After` delay in seconds. Keeping it on
    /// the error lets an application honor the archive's own instruction
    /// without exposing response headers generally.
    RateLimited(u32),
}

impl TaskError {
    /// Whether trying the same thing again could reasonably succeed.
    ///
    /// The radio on this reader powers down when idle and wakes on demand, so
    /// the first request after a quiet spell regularly fails while it comes
    /// back. That is the case this exists for.
    ///
    /// [`TaskError::Denied`] is not here because a permission does not appear
    /// on the second ask, and neither is [`TaskError::TooLarge`], because the
    /// response will be the same size next time. [`TaskError::NotFound`] is a
    /// real answer from a host that is working. [`TaskError::NoCredential`] is
    /// not here for the same reason as `Denied`: a key does not install itself
    /// between two attempts three seconds apart.
    #[must_use]
    pub const fn worth_retrying(&self) -> bool {
        matches!(self, Self::Offline | Self::Unreachable | Self::TimedOut)
    }
}

impl fmt::Display for TaskError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Denied => "the application does not hold this permission",
            Self::NoCredential => "this reader has no key for that service",
            Self::Offline => "this reader is not on a network",
            Self::Unreachable => "the host did not answer",
            Self::TooLarge => "the response was larger than the limit the task declared",
            Self::TimedOut => "the task ran out of time",
            Self::NotFound => "not found",
            Self::Unauthorized => "the host will not answer without a credential",
            Self::RateLimited(_) => "the host asked this client to slow down",
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Message {
    Hello {
        name: String,
    },
    Welcome {
        width: u16,
        height: u16,
        /// The panel's density, so an application can measure text exactly as
        /// the runtime will lay it out.
        ///
        /// Without this an application knows how many pixels it has but not
        /// how large they are, and every size in the UI layer is derived from
        /// a physical measurement. A reader deciding where to break a page
        /// would have to assume a panel, which is the one thing this platform
        /// does not do.
        pixels_per_inch: u16,
        /// The reader's accessibility preference. Applications receive this
        /// before laying out or paginating any content.
        text_scale: TextScale,
        /// Whether the panel can show colour, so an application that has a
        /// picture in colour knows whether sending it in colour buys anything
        /// for three times the bytes. Carried from protocol 17; an older
        /// application never reads it and is told nothing.
        colour_panel: bool,
        /// Whether sound can be played here at all. Many readers have no
        /// Bluetooth, and an application that only plays sound is of no use on
        /// one. Carried from protocol 23; an older application, and one
        /// talking to an older runtime, takes it that sound can be played.
        plays_audio: bool,
    },
    SetScreen(Screen),
    /// Selects the application's logical viewport for subsequent screens.
    ///
    /// Portrait is the default for clients that never send this message.
    SetOrientation(Orientation),
    Action {
        action: ActionId,
    },
    /// A held word in application-defined logical text coordinates.
    TextHold {
        action: ActionId,
        context: u64,
        start: u32,
        end: u32,
    },
    /// The run of words a held finger was drawn across, from where the first
    /// begins to where the last ends, in the coordinates the screen gave its
    /// text. Sent only to a screen that asked for sweeps. Adjusting a handle
    /// can leave just one word. An initial hold that never left its word is
    /// still a [`Self::TextHold`]. Exists from [`SWEEP_VERSION`].
    TextSweep {
        action: ActionId,
        sweep: kobo_ui::TextSweep,
    },
    Log {
        level: LogLevel,
        message: String,
    },
    Exit,
    /// An application asking the runtime to hand the panel to another one.
    ///
    /// An HTTP(S) URL names the designated browser. From protocol 19 the
    /// host can forward this same message to that browser after activation.
    /// The name is an identity, not a path. Resolving it is the runtime's job,
    /// because an application that could name a path could start anything on
    /// the device; naming an entry in a catalogue it does not control is the
    /// whole of the privilege.
    Launch {
        name: String,
    },
    /// An application asking the runtime to do something with the hardware.
    DeviceRequest(DeviceRequest),
    /// The runtime's answer to exactly one device request.
    DeviceResult(DeviceResult),
    /// An application handing work to the runtime so its event loop keeps
    /// running.
    Spawn {
        task: TaskId,
        work: Task,
    },
    Cancel {
        task: TaskId,
    },
    /// The runtime reporting how exactly one task ended.
    TaskOutcome {
        task: TaskId,
        outcome: TaskOutcome,
    },
    /// An application reading or writing its own small state.
    StoreRequest(StoreRequest),
    /// Sent by the runtime when an application gains or loses the panel.
    Lifecycle(Lifecycle),
    /// Request a generation-scoped save and task barrier before suspend.
    PrepareSuspend {
        generation: u64,
    },
    /// SDK acknowledgement after callbacks, durable replies and tasks settle.
    SuspendReady {
        generation: u64,
        ready: bool,
    },
    /// End this barrier, after resume or an aborted suspend attempt.
    Resume {
        generation: u64,
        reason: WakeReason,
    },
    /// A due scheduled wake, delivered only to the application that requested it.
    ScheduledWake {
        occurrence: u64,
    },
    /// The runtime's answer to exactly one store request.
    StoreResult(StoreResult),
    /// An application driving a terminal the runtime owns.
    ShellRequest(ShellRequest),
    /// The runtime reporting what the program on that terminal did.
    ShellEvent(ShellEvent),
    /// The hall sensor changed: a magnet arrived, or left.
    ///
    /// Unsolicited, and therefore not a [`DeviceResult`]. Device answers are
    /// matched to the request that produced them and one with nothing
    /// outstanding is dropped, which is right for answers and wrong for
    /// something the world did on its own. This is the same shape as
    /// [`Message::Lifecycle`]: the runtime saying what changed, unprompted.
    ///
    /// Only changes are sent. The sensor bounces while a magnet is moved past
    /// it slowly, and an application acting on every edge would act several
    /// times for one deliberate gesture.
    CoverChanged {
        magnet_present: bool,
    },
    /// A physical page-turn key was pressed, already resolved to intent.
    ///
    /// Unsolicited, the same shape as [`Message::CoverChanged`]. The runtime
    /// owns the raw keycodes and how the reader is held; an application only
    /// ever hears which way the reader wants to go. Sent on the press, not
    /// the release, because a page turn should not wait for a finger to lift.
    ///
    /// An application that does nothing with this does nothing — there is no
    /// runtime fallback, deliberately.
    PageTurn {
        forward: bool,
    },
    /// Hands a decoded picture to the runtime, to be referred to afterwards by
    /// `handle`.
    ///
    /// Pictures travel once and out of band because a screen is re-sent whole
    /// on every change. Sending one again on each repaint would put a cover on
    /// the wire for every tap, and a shelf of them would exceed a frame.
    ///
    /// Replacing a live handle is allowed and is how an application updates a
    /// picture in place.
    PutPicture {
        handle: PictureHandle,
        width: u32,
        height: u32,
        /// How `pixels` is laid out. Grey travels on the tag it always has;
        /// colour on one of its own, so the field costs nothing on the wire.
        format: PictureFormat,
        /// Row major, exactly `width * height * format.bytes_per_pixel()`
        /// bytes: one grey byte, or red, green and blue.
        pixels: Vec<u8>,
    },
    /// Starts an atomic picture upload larger than one protocol frame.
    BeginPicture {
        handle: PictureHandle,
        width: u32,
        height: u32,
        format: PictureFormat,
    },
    /// One in-order span of a picture started by [`Message::BeginPicture`].
    ///
    /// Bytes in the format the upload was begun with; a chunk does not carry
    /// the format itself, so its boundaries need not fall on a pixel.
    PictureChunk {
        handle: PictureHandle,
        offset: u32,
        pixels: Vec<u8>,
    },
    /// Makes a completely received upload visible to screens.
    CommitPicture {
        handle: PictureHandle,
    },
    /// Releases a picture. The runtime also drops every picture an application
    /// holds when it exits, so this is for applications that outlive their own
    /// pictures rather than a requirement.
    DropPicture {
        handle: PictureHandle,
    },
    /// Hands one bounded TrueType/OpenType publisher face to the runtime.
    PutFont {
        handle: FontHandle,
        name: String,
        bytes: Vec<u8>,
    },
    /// Releases a publisher face and its glyph cache.
    DropFont {
        handle: FontHandle,
    },
    /// The runtime's notices, sent to the launcher when it starts and again
    /// whenever the list changes. Unsolicited, like [`Self::CoverChanged`].
    /// Requires [`NOTICES_VERSION`].
    Notices(NoticeList),
    /// The runtime asking the application it just brought forward to open
    /// the file announced by a notice, using its library ID. Sent only to
    /// Books and Audiobooks. Requires [`NOTICES_VERSION`].
    OpenDocument {
        id: String,
    },
    /// An application saying whether it wants the keys of a connected
    /// keyboard, for as long as it is in front.
    ///
    /// Not listening is the default for an application that never sends
    /// this, as portrait is for one that never sends
    /// [`Message::SetOrientation`]. It is not answered: whether a keyboard is
    /// connected changes while the application runs, and the keys arriving is
    /// the only report of it worth having. Requires [`KEYBOARD_VERSION`].
    ListenForKeys {
        listening: bool,
    },
    /// An application saying whether it wants to be told how the reader is
    /// held: upright or on its side.
    ///
    /// For an application that turns its page with the reader. Not watching
    /// is the default. The runtime answers at once with [`Message::Held`],
    /// so the application learns whether this reader can tell at all, and
    /// again each time the answer changes. Requires [`HOLD_VERSION`].
    WatchOrientation {
        watching: bool,
    },
    /// How the reader is being held, as far as it has been able to tell.
    ///
    /// `None` until the reader has reported a way up in this session, which
    /// a reader with no sensor for it never does. The runtime does not guess
    /// from the model: a sensor is known to be there when it has spoken, so
    /// an application offers its own switch until then and need not know one
    /// reader from another.
    ///
    /// This reports and nothing more. The panel is turned by
    /// [`Message::SetOrientation`], as it always was, so an application that
    /// would rather stay as it is simply does not ask. Lying flat is not a
    /// way up, and leaves the last answer standing. Requires
    /// [`HOLD_VERSION`].
    Held {
        orientation: Option<Orientation>,
    },
    /// An application saying which way its page lies when it is sideways,
    /// for a reader that cannot tell which way it is held.
    ///
    /// The page turns a quarter clockwise unless this says otherwise. An
    /// owner whose stand or case holds the reader on its other side asks for
    /// the other way, and a reader that does report how it is held turns the
    /// page by that again the next time it is turned. Not answered. Requires
    /// [`SIDEWAYS_TURN_VERSION`].
    TurnSideways {
        turn: LandscapeTurn,
    },
    /// A key was pressed on a keyboard connected to the reader.
    ///
    /// Unsolicited, the same shape as [`Message::PageTurn`], and sent only to
    /// the application in front once it has asked to listen. While the
    /// runtime's own text field is open the keys type into that field
    /// instead, and the application hears the finished text as it would have
    /// from the keys on the panel. Requires [`KEYBOARD_VERSION`].
    Key(KeyPress),
}

/// The most bytes carried in one direction of a terminal in a single message.
///
/// Output is chunked at this size and input is refused above it. A program
/// printing a large file must not be able to build a frame larger than the
/// panel could ever show, and a bound the sender and receiver both know is the
/// only way a stream stays bounded without either side trusting the other.
pub const MAX_SHELL_CHUNK: usize = 4096;

/// Everything an application can ask of its terminal.
///
/// The application never holds the descriptor. It says what it wants typed and
/// what size the grid is; the runtime owns the pseudo-terminal, the child
/// process and the decision about whether this application may have one at
/// all. That is the same rule as the framebuffer and the network: the
/// dangerous object stays behind the daemon.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ShellRequest {
    /// Starts a terminal of the given grid. One per application.
    Open { columns: u16, rows: u16 },
    /// Keystrokes, already encoded as the bytes a terminal expects.
    Input(Vec<u8>),
    /// The grid changed.
    Resize { columns: u16, rows: u16 },
    /// Ends the program and releases the terminal.
    Close,
}

/// What the runtime reports back about a terminal.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ShellEvent {
    /// The terminal exists and the program is running.
    Opened,
    /// Bytes the program printed, in the order it printed them.
    Output(Vec<u8>),
    /// The program finished. A terminal is never reopened implicitly.
    Closed { status: i32 },
    /// The request was refused, and why.
    Refused(ShellError),
}

/// Why a terminal request was refused.
///
/// Distinct reasons rather than one failure, because they call for different
/// answers: a missing permission is a manifest problem the developer fixes, a
/// build without a terminal backend is a platform limit nobody can fix from an
/// application, and asking twice is a bug in the application itself.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum ShellError {
    /// The application did not declare the capability.
    NotPermitted = 0,
    /// This build has no terminal to give.
    Unavailable = 1,
    /// A terminal is already open for this application.
    AlreadyOpen = 2,
    /// There is no terminal to act on.
    NotOpen = 3,
    /// The program could not be started.
    Failed = 4,
}

impl TryFrom<u8> for ShellError {
    type Error = ProtocolError;

    fn try_from(tag: u8) -> Result<Self, ProtocolError> {
        Ok(match tag {
            0 => Self::NotPermitted,
            1 => Self::Unavailable,
            2 => Self::AlreadyOpen,
            3 => Self::NotOpen,
            4 => Self::Failed,
            _ => return Err(ProtocolError::InvalidValue("shell error")),
        })
    }
}

/// Everything an application can ask of its own store.
///
/// # Why keys and not paths
///
/// An application that can name a path can name `../../../etc/init.d/rcS`, and
/// then every caller for the rest of time has to remember to sanitise it. A key
/// namespace deletes the entire class of mistake instead of defending against
/// it: there is no syntax here that can express somewhere else.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StoreRequest {
    /// Writes a value, replacing whatever was there.
    Save { key: String, value: Vec<u8> },
    /// Reads a value back. A key that was never written is not an error.
    Load { key: String },
    /// Removes a key.
    Forget { key: String },
    /// Lists the keys this application has written.
    List,
    /// Writes part of a blob, at a byte offset within it.
    ///
    /// Offsets rather than an append cursor: a write that is retried after a
    /// disconnection must land in the same place, and a cursor the two sides
    /// disagree about is a file with a hole or a repeat in the middle of it.
    /// `last` finishes the blob, which is when it becomes readable under its
    /// name, until then a half-written book is not something that can be
    /// opened and found wanting.
    ShelfWrite {
        name: String,
        offset: u32,
        bytes: Vec<u8>,
        last: bool,
    },
    /// Reads part of a blob.
    ShelfRead {
        name: String,
        offset: u32,
        length: u32,
    },
    /// Removes a blob, and any half-written copy of it.
    ShelfRemove { name: String },
    /// Lists the blobs this application has finished writing, with their sizes.
    ShelfList,
}

/// Where an application stands relative to the panel.
///
/// An application is not stopped when the reader leaves it. It keeps its
/// process, its memory and its work in flight, and is told it is no longer
/// being looked at. Coming back is then instant and shows exactly what was
/// left, which on a device where a restart costs a full refresh and a reload
/// is the difference between switching and starting over.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Lifecycle {
    /// This application owns the panel. Draw.
    Foreground,
    /// Something else owns the panel. Keep working, but nothing drawn now will
    /// be seen until this comes back, so this is the moment to save.
    Background,
}

/// Why a suspend barrier ended. An abort is a wake event without kernel sleep.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum WakeReason {
    Cancelled = 0,
    PowerButton = 1,
    Cover = 2,
    Touch = 3,
    Scheduled = 4,
    Usb = 5,
    Charging = 6,
    Backend = 7,
}
impl WakeReason {
    #[must_use]
    pub const fn from_wire(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Cancelled),
            1 => Some(Self::PowerButton),
            2 => Some(Self::Cover),
            3 => Some(Self::Touch),
            4 => Some(Self::Scheduled),
            5 => Some(Self::Usb),
            6 => Some(Self::Charging),
            7 => Some(Self::Backend),
            _ => None,
        }
    }
}

/// The runtime's answer to exactly one [`StoreRequest`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StoreResult {
    Saved {
        key: String,
    },
    /// `None` means the key has never been written, which is the ordinary
    /// first-run answer rather than a failure.
    Loaded {
        key: String,
        value: Option<Vec<u8>>,
    },
    Forgotten {
        key: String,
    },
    Keys(Vec<String>),
    Denied(StoreError),
    /// A piece of a blob landed. `size` is how much of it exists so far.
    ShelfWritten {
        name: String,
        size: u32,
    },
    /// A piece of a blob. `size` is the whole blob's length, so a reader knows
    /// when to stop asking without a separate round trip to find out.
    ShelfRead {
        name: String,
        offset: u32,
        bytes: Vec<u8>,
        size: u32,
    },
    ShelfRemoved {
        name: String,
    },
    Shelf(Vec<(String, u32)>),
}

/// Why a store request was refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum StoreError {
    /// The key was empty, too long, or used a character outside the allowed
    /// set. Refused rather than rewritten, so two keys can never collide into
    /// one after sanitising.
    BadKey = 1,
    /// The value was larger than [`MAX_STORE_VALUE`], or the application
    /// already holds [`MAX_STORE_KEYS`] keys.
    TooFull = 2,
    /// The store itself could not be written, or this session has none. The
    /// previous value survives.
    ///
    /// There is deliberately no "not permitted" here. An application's own
    /// state is not a privilege it has to ask for, any more than a phone asks
    /// permission to remember which tab you were on.
    Unwritable = 3,
    /// The card itself is too near full. Distinct from [`StoreError::TooFull`],
    /// which is about this application's own allowance: this one means the
    /// write was refused to leave the stock reader's library room to breathe,
    /// and deleting something of this application's own may not help.
    NoRoom = 4,
    /// No blob of that name, or the offset does not line up with what is
    /// already there. Writes are appends: a piece that would leave a hole in
    /// the middle of a book is refused rather than padded, because a book with
    /// a hole in it opens and is wrong, which is harder to notice than a book
    /// that does not open at all.
    Missing = 5,
}

impl TryFrom<u8> for StoreError {
    type Error = ProtocolError;

    fn try_from(value: u8) -> Result<Self, ProtocolError> {
        match value {
            1 => Ok(Self::BadKey),
            2 => Ok(Self::TooFull),
            3 => Ok(Self::Unwritable),
            4 => Ok(Self::NoRoom),
            5 => Ok(Self::Missing),
            _ => Err(ProtocolError::InvalidValue("store error")),
        }
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::BadKey => "that is not a usable key",
            Self::TooFull => "there is no room for that",
            Self::Unwritable => "the store could not be written",
            Self::NoRoom => "the card is too nearly full to write that",
            Self::Missing => "there is nothing there to read",
        })
    }
}

/// Whether a key is one the store will accept.
///
/// Lowercase letters, digits, `.`, `-` and `_`. A leading dot is refused so a
/// key can never become a hidden file, and `..` cannot be spelled at all.
#[must_use]
pub fn is_valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= MAX_STORE_KEY_LEN
        && !key.starts_with('.')
        && key.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || b".-_".contains(&byte)
        })
}

/// Whether a key is one the runtime may evict to make room for another.
///
/// A cache key holds something that came from somewhere else and can come from
/// there again. Anything that cannot be fetched a second time -- a place in a
/// book, a list of subscriptions -- must not be written under one.
#[must_use]
pub fn is_cache_key(key: &str) -> bool {
    key.starts_with(CACHE_PREFIX)
}

/// Every hardware operation an application can ask for.
///
/// Applications never open a device node. They describe an intent, the runtime
/// decides whether to honour it, and the answer is always explicit.
/// Which published update stream the runtime follows.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum UpdateChannel {
    /// Normal releases. This remains the default for existing readers.
    #[default]
    Stable,
    /// Prerelease platform and application catalog releases.
    Beta,
}

impl UpdateChannel {
    const fn wire(self) -> u8 {
        match self {
            Self::Stable => 0,
            Self::Beta => 1,
        }
    }

    fn from_wire(value: u8) -> Result<Self, ProtocolError> {
        match value {
            0 => Ok(Self::Stable),
            1 => Ok(Self::Beta),
            _ => Err(ProtocolError::InvalidValue("update channel")),
        }
    }
}

#[derive(Clone, Eq, PartialEq)]
pub struct SecretValue(String);

impl SecretValue {
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("[redacted]")
    }
}

impl From<String> for SecretValue {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl From<&str> for SecretValue {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DeviceRequest {
    /// Report battery percentage and whether the device is charging.
    ReadBattery,
    /// Everything the gauge publishes, for a screen that shows it.
    ///
    /// Separate from [`DeviceRequest::ReadBattery`], which every session makes
    /// for the mark in the status band and which policy consults before
    /// granting expensive work. That one has to stay two numbers the kernel
    /// answers instantly. This one reads ten files and is asked only when
    /// somebody has opened a battery screen and is looking at it.
    ReadBatteryDetail,
    /// Asks where the magnet is now.
    ///
    /// An application is told about changes without asking, but a change is
    /// only useful to something that knows the state it changed from. This is
    /// how a screen that has just opened finds that out.
    ReadCover,
    /// Keep Wi-Fi associated for at most this many seconds.
    HoldWifi { seconds: u32 },
    /// Release a Wi-Fi hold early.
    ReleaseWifi,
    /// Keep the device out of suspend for at most this many seconds.
    KeepAwake { seconds: u32 },
    /// Release a wake hold early.
    AllowSleep,
    /// Ask to be woken again after this many seconds.
    ScheduleWake { seconds: u32 },
    /// Cancel a pending scheduled wake.
    CancelWake,
    /// Set the front light to a percentage.
    SetFrontlight { percent: u8 },
    /// Report the current front light percentage.
    ReadFrontlight,
    /// Report the warmth of the front light, answered with
    /// [`DeviceResult::Warmth`], or refused as unsupported on a reader whose
    /// warmth this runtime cannot set. Requires [`WARMTH_VERSION`].
    ReadWarmth,
    /// Set the warmth of the front light to the setting nearest `percent`,
    /// where 0 is the coolest light the reader makes and 100 the warmest.
    /// Answered as [`DeviceRequest::ReadWarmth`] is, with where the lamp
    /// then stands. Requires [`WARMTH_VERSION`].
    SetWarmth { percent: u8 },
    /// End the whole Cobalt session and hand the reader back to Kobo, as
    /// closing the launcher does.
    ///
    /// An application's [`Message::Exit`] only closes that application and
    /// returns to the launcher, which is right everywhere except under a
    /// staged update: there the owner has to leave Cobalt for the update to
    /// take over, and a button that lands on the Apps tab leaves them looking
    /// for the way out. Settings only, and never answered: the session ends
    /// instead. Requires [`RETURN_TO_READER_VERSION`].
    ReturnToReader,
    /// Report whether the Bluetooth controller is available and powered.
    ReadBluetooth,
    /// Power the Bluetooth controller on or off.
    SetBluetooth { enabled: bool },
    /// Discover nearby and remembered Bluetooth devices.
    ScanBluetooth,
    /// Pair with a Bluetooth device by its canonical address.
    PairBluetooth { address: String },
    /// Connect a paired Bluetooth device.
    ConnectBluetooth { address: String },
    /// Disconnect a Bluetooth device without forgetting it.
    DisconnectBluetooth { address: String },
    /// Remove a remembered Bluetooth pairing.
    ForgetBluetooth { address: String },
    /// Report Wi-Fi power and association state.
    ReadWifi,
    /// Power the Wi-Fi interface on or off.
    SetWifi { enabled: bool },
    /// Discover nearby Wi-Fi networks.
    ScanWifi,
    /// Join a Wi-Fi network. An empty password means an open network.
    JoinWifi { ssid: String, password: String },
    /// Leave the current Wi-Fi network without powering the radio off.
    DisconnectWifi,
    /// Report the active audio source and transport state.
    ReadAudio,
    /// Prepare a shelf file or HTTPS stream for playback.
    LoadAudio { source: AudioSource },
    /// Start or resume the prepared source.
    PlayAudio,
    /// Pause without discarding the prepared source or position.
    PauseAudio,
    /// Seek to an absolute position in the prepared source.
    SeekAudio { position_ms: u32 },
    /// Stop playback and return to the beginning of the prepared source.
    StopAudio,
    /// Set software playback volume as a percentage.
    SetAudioVolume { percent: u8 },
    /// Replace the installed Cobalt with a downloaded release archive.
    ///
    /// The runtime fetches `url`, refuses the bytes unless their SHA-256
    /// digest is exactly `sha256`, unpacks them beside the install and swaps
    /// the folders, keeping the old install for one step of rollback. The
    /// root filesystem is never written, so the worst a bad archive can do
    /// is fail to start; the reader itself cannot be harmed.
    Update { url: String, sha256: String },
    /// Enumerate app-store applications currently installed on this reader.
    ListInstalledApps,
    /// Read the last verified app catalog without using the network.
    ReadAppCatalog,
    /// Fetch and verify the current app catalog from Cobalt's fixed source.
    RefreshAppCatalog,
    /// Install or update one catalog application by stable identity.
    InstallApp { id: String },
    /// Report how much of the application being installed has arrived.
    /// Answered with [`DeviceResult::AppInstall`]. Requires
    /// [`APP_PROGRESS_VERSION`].
    ReadAppInstall,
    /// Give up the download of the application being installed. What asked
    /// for it is answered as for any download that broke off, and what was
    /// installed before stays. Once all of it has arrived there is nothing
    /// left to stop. Requires [`APP_PROGRESS_VERSION`].
    StopAppInstall,
    /// Remove one app-store application by stable identity.
    UninstallApp { id: String },
    /// Look up one selected word using only runtime-installed dictionaries.
    LookupWord {
        word: String,
        language: Option<String>,
    },
    /// Report the current browser-link state.
    ReadAppLink,
    /// Begin a new browser-link attempt.
    BeginAppLink,
    /// Poll for pairing and remote installation progress.
    PollAppLink,
    /// Disconnect every paired browser.
    DisconnectAppLink,
    /// Report which automatic updates the runtime performs on its own.
    ReadAutoUpdate,
    /// Choose which automatic updates the runtime performs on its own. Both
    /// switches travel together so two writes cannot interleave and leave a
    /// mixture neither screen chose.
    SetAutoUpdate { cobalt: bool, apps: bool },
    /// Report what this runtime is and what it is running on.
    ///
    /// Asked when somebody opens a screen that shows it, in the same spirit
    /// as [`DeviceRequest::ReadBatteryDetail`]: the session already proved
    /// this identity at startup, so answering is a read, not a probe.
    ReadIdentity,
    /// Report which published update stream the runtime follows.
    ReadUpdateChannel,
    /// Select the published update stream used for platform and app updates.
    SetUpdateChannel { channel: UpdateChannel },
    /// Report the time zone the owner picked, answered with
    /// [`DeviceResult::TimeZone`]. Settings only; requires
    /// [`TIME_ZONE_VERSION`].
    ReadTimeZone,
    /// Keep `zone`, a standard zone name such as `Asia/Kolkata`, as the
    /// reader's time zone; empty forgets the choice. The runtime refuses a
    /// zone it does not know. Settings only; requires [`TIME_ZONE_VERSION`].
    SetTimeZone { zone: String },
    /// Install or replace one runtime-owned credential for the calling app.
    ///
    /// The runtime authorizes the app/name pair before writing anything.
    /// Applications may submit a value entered by the owner, but cannot read
    /// the stored value back.
    SetSecret { name: String, value: SecretValue },
    /// Save account details together with their owner-selected HTTPS server.
    /// The runtime keeps the destination and value in one atomic record.
    SetServerSecret {
        name: String,
        server: String,
        value: SecretValue,
    },
    /// List documents already on the card and in the stock reader's library.
    ///
    /// The application never names a path. What comes back is an opaque id
    /// and the few facts a shelf needs; reading the bytes is a second ask.
    ListLibrary,
    /// Read one library document by the identifier a listing returned.
    ReadLibrary { id: String },
    /// Read part of one library document: at most `length` bytes of it,
    /// starting `offset` bytes in.
    ///
    /// A document handed over whole has to fit the frame it travels in, which
    /// kept every book over [`MAX_LIBRARY_DOCUMENT_BYTES`] closed. A range is
    /// read by seeking, so the runtime never holds more of a book than it was
    /// asked for, and a book of any size the library lists can be had in
    /// pieces. Each range is a request of its own: the identifier is resolved
    /// and checked again for every one, and nothing is held open between
    /// them. Answered with [`DeviceResult::LibraryRange`]. Requires
    /// [`LIBRARY_RANGE_VERSION`].
    ReadLibraryRange {
        id: String,
        offset: u32,
        /// From one byte to [`MAX_LIBRARY_RANGE_BYTES`].
        length: u32,
    },
    /// List the audiobooks on the reader: every file the runtime can play,
    /// and every folder of them that reads as one book, under the same
    /// roots the library is listed from. Requires [`AUDIOBOOK_VERSION`].
    ListAudio,
    /// Ask what the prepared audio source says about itself: its title,
    /// author, chapters and cover. Answered with [`DeviceResult::AudioDetail`]
    /// once a load has finished, and refused before. Requires
    /// [`AUDIOBOOK_VERSION`].
    ReadAudioDetail,
    /// Play the prepared source faster or slower without changing its pitch,
    /// as a percentage of its own speed. The runtime clamps to what sounds
    /// acceptable and the next audio reading says what it kept. Requires
    /// [`AUDIOBOOK_VERSION`].
    SetAudioSpeed { percent: u16 },
    /// Ask which of these runtime-owned credentials are installed.
    ///
    /// Presence only, never values. An application that spends several
    /// provider accounts on one piece of work checks them all before
    /// spending the first, so a missing key is reported before anything
    /// is paid for rather than after the second provider answered.
    /// Additive on a new tag: older sides refuse the frame rather than
    /// misreading it.
    CheckSecrets { names: Vec<String> },
    /// Ask the owner to type something, on a keyboard the runtime draws.
    ///
    /// The runtime takes the panel, draws the field and the keys with its own
    /// fonts, reads the taps itself and answers once, with
    /// [`DeviceResult::Text`], when the owner submits or backs out. Before
    /// this, every application drew the keys out of grid cells, so a missing
    /// key was fixed one Store release at a time and every password passed
    /// through the application that drew the field.
    ///
    /// `prompt` says what is being asked for, `hint` is one optional line
    /// under it, `initial` is text already in the field and `submit` labels
    /// the key that accepts it. `kind` chooses the keys the field opens on.
    ///
    /// A [`kobo_ui::FieldKind::Secret`] field names `save_as`, and the runtime
    /// writes what was typed into the calling application's own secret
    /// namespace exactly as [`DeviceRequest::SetSecret`] would, then answers
    /// [`TextOutcome::Saved`]. The application never receives the value, so
    /// it starts empty and cannot be given one. Every other kind leaves
    /// `save_as` empty and is answered with the text.
    ///
    /// Requires [`TEXT_ENTRY_VERSION`].
    TypeText {
        prompt: String,
        hint: String,
        initial: String,
        submit: String,
        kind: kobo_ui::FieldKind,
        save_as: Option<SecretTarget>,
    },
    /// Mark every notice read: the owner has opened the list. Launcher only;
    /// requires [`NOTICES_VERSION`].
    MarkNoticesRead,
    /// Forget every notice. Launcher only; requires [`NOTICES_VERSION`].
    ClearNotices,
    /// Open what one notice names, such as the article that arrived, in the
    /// application that reads it. Launcher only; requires
    /// [`NOTICES_VERSION`].
    OpenNotice { id: u64 },
    /// Delete one book or article, by the identifier a listing gave it.
    ///
    /// The one write the library allows, and only of a file the owner put on
    /// the reader's storage or its memory card. What the Kobo Store
    /// downloaded, what another application keeps and what a computer syncs
    /// are never in reach. Books only; requires [`ARTICLES_VERSION`].
    RemoveDocument { id: String },
}

/// Where the runtime keeps a secret typed into a [`DeviceRequest::TypeText`]
/// field.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SecretTarget {
    /// The secret's name in the calling application's namespace, held to the
    /// same review as [`DeviceRequest::SetSecret`].
    pub name: String,
    /// The HTTPS server an account is bound to, kept in one record with it as
    /// [`DeviceRequest::SetServerSecret`] does.
    pub server: Option<String>,
    /// For an HTTP Basic account, the username typed on the screen before.
    ///
    /// The runtime stores `username:password`, the shape a Basic credential
    /// has always been stored in, so the password is the only part that has
    /// to stay out of the application. A username is shown on screen anyway.
    pub username: Option<String>,
}

impl SecretTarget {
    /// A plain secret, such as an access token, under `name`.
    #[must_use]
    pub fn named(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            server: None,
            username: None,
        }
    }

    /// The device request that would store `value` here, which is how the
    /// runtime stores a typed secret: one validation and one write path for
    /// a secret whether it was typed on the reader or handed over.
    #[must_use]
    pub fn install(&self, value: &str) -> DeviceRequest {
        let value = match &self.username {
            Some(username) => SecretValue::new(format!("{username}:{value}")),
            None => SecretValue::new(value),
        };
        match &self.server {
            Some(server) => DeviceRequest::SetServerSecret {
                name: self.name.clone(),
                server: server.clone(),
                value,
            },
            None => DeviceRequest::SetSecret {
                name: self.name.clone(),
                value,
            },
        }
    }
}

/// How a [`DeviceRequest::TypeText`] field ended.
///
/// Every answer to that request is one of these, refusals included, rather
/// than the general [`DeviceResult::Denied`] and [`DeviceResult::Failed`].
/// A field stays open for as long as the owner takes, and other requests are
/// answered while it does, so the application has to be able to tell this
/// answer from theirs by its shape alone.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TextOutcome {
    /// What the owner typed and accepted. Never a secret.
    Typed(String),
    /// A secret was typed and written to the application's namespace. The
    /// value itself stays with the runtime.
    Saved,
    /// The owner backed out. Nothing was typed into anything.
    Cancelled,
    /// The runtime would not open the field, with the reason.
    Denied(DenyReason),
    /// The field was answered but the secret could not be written.
    Failed(DeviceError),
}

/// The longest prompt a text field may carry, in bytes.
pub const MAX_TEXT_PROMPT_LEN: usize = 256;
/// The longest line of guidance under a prompt, in bytes.
pub const MAX_TEXT_HINT_LEN: usize = 512;
/// The longest label for the key that accepts a field, in bytes.
pub const MAX_TEXT_SUBMIT_LEN: usize = 32;
/// The most a field may hold, in bytes: the keyboard's character limit at the
/// widest a character can be encoded.
pub const MAX_TYPED_LEN: usize = 4 * kobo_ui::keyboard::MAX_TEXT;

/// Whether `text` is something the keyboard could have typed into a field.
fn valid_typed(text: &str) -> bool {
    text.len() <= MAX_TYPED_LEN
        && text.chars().count() <= kobo_ui::keyboard::MAX_TEXT
        && !text.chars().any(char::is_control)
}

fn valid_label(text: &str, limit: usize, required: bool) -> bool {
    (!required || !text.trim().is_empty())
        && text.len() <= limit
        && !text.chars().any(char::is_control)
}

/// Checked at both ends of the wire, so a runtime is never asked to draw a
/// field it cannot honour and an application is never told it was.
fn valid_text_request(
    prompt: &str,
    hint: &str,
    initial: &str,
    submit: &str,
    kind: kobo_ui::FieldKind,
    save_as: Option<&SecretTarget>,
) -> bool {
    let secret = kind == kobo_ui::FieldKind::Secret;
    valid_label(prompt, MAX_TEXT_PROMPT_LEN, true)
        && valid_label(hint, MAX_TEXT_HINT_LEN, false)
        && valid_label(submit, MAX_TEXT_SUBMIT_LEN, true)
        && valid_typed(initial)
        && secret == save_as.is_some()
        && (!secret || initial.is_empty())
        && save_as.is_none_or(|target| {
            valid_app_id(&target.name)
                && target.server.as_deref().is_none_or(valid_secret_server)
                && target.username.as_deref().is_none_or(|username| {
                    !username.is_empty()
                        && username.len() <= MAX_APP_SECRET_BYTES
                        && !username.contains(':')
                        && !username.chars().any(char::is_control)
                })
        })
}

/// Current state of the runtime-owned Store browser link.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AppLinkState {
    Unpaired,
    Pairing {
        code: String,
        url: String,
        expires_in: u32,
    },
    Paired {
        browsers: u8,
    },
}

/// Result of processing one remotely requested application installation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RemoteInstallOutcome {
    None,
    Installed {
        id: String,
    },
    Updated {
        id: String,
    },
    AlreadyInstalled {
        id: String,
    },
    Included {
        id: String,
    },
    Unavailable {
        id: String,
    },
    RequiresCobalt {
        id: String,
        minimum_cobalt_version: String,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DictionaryEntry {
    pub dictionary: String,
    pub language: String,
    pub headword: String,
    pub definition: String,
}

/// Everything the gauge publishes that is worth putting in front of a reader.
///
/// Separate from the two fields in [`DeviceResult::Battery`] because the two
/// have different jobs. That one is read on every session for the mark in the
/// status band and for the policy rule about expensive work on a low battery,
/// so it stays what the kernel can answer instantly. This is read only when
/// somebody has opened a battery screen and asked.
///
/// Every field is optional. These readings are a vendor driver's choice, not a
/// kernel guarantee: the Clara BW publishes all of them and another reader may
/// publish half. A field that is missing is left out of the screen rather than
/// shown as zero, for the same reason an unreadable gauge draws no mark.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BatteryDetail {
    /// Charge remaining, 0 to 100.
    pub percent: Option<u8>,
    /// `Charging`, `Discharging`, `Full`, `Not charging`.
    pub status: Option<String>,
    /// The driver's own verdict: `Good`, `Overheat`, `Cold`, and so on.
    pub health: Option<String>,
    /// `Li-ion` and friends.
    pub technology: Option<String>,
    /// Tenths of a degree Celsius, as the kernel reports it.
    pub decidegrees: Option<i32>,
    /// Microvolts across the pack.
    pub microvolts: Option<i32>,
    /// Microamps. Negative while discharging, positive while charging.
    pub microamps: Option<i32>,
    /// Microamp-hours currently held.
    pub charge_now: Option<i32>,
    /// Microamp-hours the pack holds today when full.
    pub charge_full: Option<i32>,
    /// Microamp-hours it held when new. Together with `charge_full` this is
    /// the only honest measure of how worn the battery is.
    pub charge_full_design: Option<i32>,
}

impl BatteryDetail {
    /// How much of the original capacity the pack still holds, 0 to 100.
    ///
    /// `None` when either figure is missing or the design capacity is zero,
    /// rather than a percentage computed from a divisor nobody supplied.
    #[must_use]
    pub fn health_percent(&self) -> Option<u8> {
        let (full, design) = (self.charge_full?, self.charge_full_design?);
        if design <= 0 || full <= 0 {
            return None;
        }
        let percent = i64::from(full) * 100 / i64::from(design);
        Some(u8::try_from(percent.clamp(0, 100)).unwrap_or(0))
    }

    /// Whole minutes until empty at the current draw, or until full.
    ///
    /// `None` when the pack is idle or the current is not published, because
    /// dividing by a current of zero gives an estimate of forever and showing
    /// that is worse than showing nothing.
    #[must_use]
    pub fn minutes_remaining(&self) -> Option<u32> {
        let current = self.microamps?;
        if current == 0 {
            return None;
        }
        let held = self.charge_now?;
        let charge = if current > 0 {
            i64::from(self.charge_full?.saturating_sub(held))
        } else {
            i64::from(held)
        };
        if charge <= 0 {
            return None;
        }
        let minutes = charge * 60 / i64::from(current.abs());
        u32::try_from(minutes).ok()
    }
}

/// The longest text any one identity field may carry.
///
/// Firmware versions, kernel releases, profile names and model names are all
/// short. A field longer than this is not a longer truth, it is a corrupt or
/// hostile frame, and it is refused on both sides.
pub const MAX_IDENTITY_FIELD_LEN: usize = 64;

/// What this runtime is and what it is running on.
///
/// Everything here was already proved once: the session refuses to start on
/// hardware whose identity does not match a profile exactly, so these are the
/// matched values rather than fresh guesses. A screen showing them, on the
/// panel of the reader they describe, is evidence that this build actually
/// ran there — which is what a reviewer wants a photograph of.
///
/// Empty strings mean the value has no source on this host, as firmware and
/// kernel do in the simulator. The serial number is deliberately absent: it
/// identifies the owner's unit, and a screen made to be photographed and
/// shared must not carry it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DeviceIdentity {
    /// The matched profile's stable name, `CLARA_BW_391` for example.
    pub profile_id: String,
    /// The human name of the reader, `Kobo Clara BW` for example.
    pub model: String,
    /// The vendor's device code, `391` for example. Zero in the simulator.
    pub device_code: u16,
    /// The firmware version the reader is running.
    pub firmware: String,
    /// The kernel release the reader is running.
    pub kernel: String,
    /// The version this runtime was compiled as.
    pub runtime_version: String,
    /// Panel width in pixels, from the matched profile.
    pub panel_width: u32,
    /// Panel height in pixels, from the matched profile.
    pub panel_height: u32,
}

impl DeviceIdentity {
    /// Whether the reader's panel can show colour.
    ///
    /// Read from the profile name rather than a field of its own, because the
    /// identity frame is a fixed shape older runtimes already send and an
    /// added field would be misread by them rather than refused. The profile
    /// names follow the products, and every panel with a colour filter is
    /// sold with "Colour" in its name; the profile crate holds a test that
    /// keeps its colour flag and its names in step, so this stays true as
    /// panels are added. An application that gets `true` may send a picture
    /// with `PictureFormat::Rgb`; one that gets `false` should not, since it
    /// would cost three times the bytes to be drawn as grey.
    #[must_use]
    pub fn colour_panel(&self) -> bool {
        const NAME: &[u8] = b"colour";
        self.profile_id
            .as_bytes()
            .windows(NAME.len())
            .any(|window| window.eq_ignore_ascii_case(NAME))
    }
}

fn validate_identity(identity: &DeviceIdentity) -> Result<(), ProtocolError> {
    for text in [
        &identity.profile_id,
        &identity.model,
        &identity.firmware,
        &identity.kernel,
        &identity.runtime_version,
    ] {
        if text.len() > MAX_IDENTITY_FIELD_LEN {
            return Err(ProtocolError::InvalidValue("identity field"));
        }
    }
    Ok(())
}

/// The runtime's answer to a device request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DeviceResult {
    /// The request was carried out and needs no value.
    Done,
    /// A time-bounded request was granted, possibly for less than was asked.
    Granted { seconds: u32 },
    /// Battery state.
    Battery { percent: u8, charging: bool },
    /// Everything the gauge publishes. See [`BatteryDetail`].
    BatteryDetail(BatteryDetail),
    /// Where the magnet is, and whether this reader can tell.
    ///
    /// `available` is false on a reader with no hall sensor, which is a
    /// different answer from a sensor that reports no magnet.
    Cover {
        available: bool,
        magnet_present: bool,
    },
    /// Front light state.
    Frontlight { percent: u8 },
    /// The warmth of the front light: where it stands, from 0 at the coolest
    /// to 100 at the warmest, and how many settings the lamp has between and
    /// including the two, which is 11 on every reader known.
    ///
    /// The count is here because the control is coarse. A caller that moves
    /// the warmth one setting at a time works out the next percentage from
    /// it, and each request then moves the lamp exactly once. Requires
    /// [`WARMTH_VERSION`].
    Warmth { percent: u8, steps: u8 },
    /// How many bytes of the application being installed are here, of how
    /// many. Both are zero while none is on its way, and before the first of
    /// one has arrived. Requires [`APP_PROGRESS_VERSION`].
    AppInstall { done: u32, total: u32 },
    /// Bluetooth controller state and the bounded set currently known.
    Bluetooth {
        available: bool,
        enabled: bool,
        devices: Vec<BluetoothDevice>,
        /// Whether leaving this session will reboot the reader rather than
        /// hand the panel back to it.
        ///
        /// The Clara BW's `MediaTek` radio driver cannot be initialised twice in
        /// one boot, so once Cobalt has touched that stack the only proven
        /// hand-back is a clean reboot. That is not a failure, but it is
        /// indistinguishable from one unless the application says so first,
        /// which is why the runtime reports it instead of keeping it private.
        restart_on_exit: bool,
    },
    /// Wi-Fi controller state and the bounded set currently known.
    Wifi {
        available: bool,
        enabled: bool,
        connected_ssid: Option<String>,
        networks: Vec<WifiNetwork>,
    },
    /// Audio backend and transport state.
    Audio {
        available: bool,
        state: AudioPlaybackState,
        position_ms: u32,
        duration_ms: u32,
        volume: u8,
    },
    /// A bounded app-store or installed-app listing.
    Apps { entries: Vec<AppInfo> },
    /// Bounded offline definitions in installed dictionary order. An empty
    /// list is an explicit no-result answer, not a transport failure.
    Dictionary {
        word: String,
        entries: Vec<DictionaryEntry>,
    },
    /// Current state of the Store browser link.
    AppLink(AppLinkState),
    /// Outcome of the latest remote installation request.
    RemoteInstall(RemoteInstallOutcome),
    /// Which automatic updates the runtime performs on its own.
    AutoUpdate { cobalt: bool, apps: bool },
    /// What this runtime is and what it is running on. See [`DeviceIdentity`].
    Identity(DeviceIdentity),
    /// The backend exists, but the requested operation failed.
    Failed(DeviceError),
    /// The request was refused, with the exact reason.
    Denied(DenyReason),
    /// Which published update stream the runtime follows.
    UpdateChannel(UpdateChannel),
    /// The time zone the owner picked, or `None` when none has been, and
    /// the minutes east of UTC the reader's clock is at now. Requires
    /// [`TIME_ZONE_VERSION`].
    TimeZone {
        zone: Option<String>,
        offset_minutes: i16,
    },
    /// Documents already on this device. See [`LibraryEntry`].
    Library {
        entries: Vec<LibraryEntry>,
        truncated: bool,
    },
    /// The bytes of one library document, or empty when it is listed but not
    /// on the card (a Kobo Store title that has not been downloaded).
    LibraryDocument { id: String, bytes: Vec<u8> },
    /// Part of one library document: the bytes from `offset`, and what the
    /// file was when they were read.
    ///
    /// `size` is the whole file's length, so a reader knows when to stop
    /// asking without a round trip to find out. Fewer bytes than were asked
    /// for means the file ends there, and none means `offset` is at or past
    /// its end.
    ///
    /// Nothing holds the file still between one range and the next, and a
    /// book can be replaced while it is being read: a sync delivers a newer
    /// copy, or the owner saves over it. `stamp` is the same for as long as
    /// the file has not been written again, so a reader that sees `stamp` or
    /// `size` differ from the first range it was given is holding pieces of
    /// two different files, and has to throw them away. It means nothing
    /// else and is not a time to show anybody. Requires
    /// [`LIBRARY_RANGE_VERSION`].
    LibraryRange {
        id: String,
        offset: u32,
        size: u32,
        stamp: u64,
        bytes: Vec<u8>,
    },
    /// The audiobooks on the reader, and whether a bound cut the walk short.
    /// Requires [`AUDIOBOOK_VERSION`].
    AudioLibrary {
        entries: Vec<AudioEntry>,
        truncated: bool,
    },
    /// What the prepared audio source says about itself. Requires
    /// [`AUDIOBOOK_VERSION`].
    AudioDetail(AudioDetail),
    /// The subset of a [`DeviceRequest::CheckSecrets`] list that is
    /// installed on this reader. Names only: a stored value never
    /// leaves the runtime, and an absent name says so by omission.
    Secrets { present: Vec<String> },
    /// How a [`DeviceRequest::TypeText`] field ended. Requires
    /// [`TEXT_ENTRY_VERSION`].
    Text(TextOutcome),
}

/// The most documents one library listing may carry.
///
/// As many as the runtime's walk of the card will find before it stops. It
/// was 400, a fifth of that, so a reader holding a few hundred more books
/// than this listed the first 400 and said the rest could not be shown, on
/// a card the runtime had already read to the end. An entry is at most 362
/// bytes, an identifier of [`MAX_LIBRARY_ID_LEN`] and a title of
/// [`MAX_LIBRARY_TITLE_LEN`] with their lengths and three small fields, so
/// the fullest listing is under three quarters of a megabyte in a frame
/// that may be eight.
///
/// The count is checked on both sides, and a listing past it is refused
/// rather than cut, which ends the session that asked. So the runtime's
/// own bound must never be raised past this one without it.
pub const MAX_LIBRARY_ENTRIES: usize = 2_000;
/// How many audiobooks one listing may name. A collection past this is
/// listed as far as this and said to be cut short.
pub const MAX_AUDIO_ENTRIES: usize = 2_000;
/// How many chapters one book may describe.
pub const MAX_AUDIO_CHAPTERS: usize = 2_000;
/// The longest title, author, narrator or album a book may describe, in
/// bytes.
pub const MAX_AUDIO_TEXT_LEN: usize = 256;
/// The longest chapter title, in bytes.
pub const MAX_AUDIO_CHAPTER_TITLE_LEN: usize = 160;
/// The largest cover a book may carry, as it was embedded: JPEG or PNG.
pub const MAX_AUDIO_COVER_BYTES: usize = 2 * 1024 * 1024;
/// The kinds an audiobook entry may be: MP3, MPEG-4, Ogg Vorbis, Ogg Opus,
/// FLAC, WAV and the firmware's `.mp3z` archive.
pub const AUDIO_KINDS: [u8; 7] = [1, 2, 3, 4, 5, 6, 7];
/// The largest identifier a library entry may use.
pub const MAX_LIBRARY_ID_LEN: usize = 256;
/// The largest title a shelf tile may carry.
pub const MAX_LIBRARY_TITLE_LEN: usize = 96;
/// The largest document handed over as one device result.
pub const MAX_LIBRARY_DOCUMENT_BYTES: usize = 4 * 1024 * 1024;
/// The most bytes one range of a library document may carry.
///
/// The piece a shelf blob moves in, [`MAX_SHELF_CHUNK`], for the same
/// reasons: a book is tens of megabytes and arrives in a hundred round trips
/// rather than a thousand, and neither side holds a frame near the limit
/// while it also holds the book being put together. It is also what the
/// runtime reads from the card in one go, on the one thread that draws the
/// panel and reads touches, so a larger piece is a longer moment in which the
/// reader does neither.
pub const MAX_LIBRARY_RANGE_BYTES: usize = MAX_SHELF_CHUNK;
/// The largest document Books opens, a range at a time.
///
/// Books decides this and keeps its reasons beside its own use of it. The
/// number stands here as well because the computer has to say, before a copy
/// that may take minutes, whether the book being sent will open when it
/// lands, and two copies of one number would one day disagree.
pub const MAX_LIBRARY_OPENABLE_BYTES: usize = 32 * 1024 * 1024;

/// One document the owner already has, as far as a shelf is concerned.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LibraryEntry {
    pub id: String,
    pub title: String,
    /// 1 EPUB, 2 Markdown, 3 HTML, 4 text, 5 PDF, 6 Kepub.
    pub kind: u8,
    pub bytes: u32,
    /// False for a Kobo Store title that is in the stock library but whose
    /// file is not on the card.
    pub on_card: bool,
}

impl LibraryEntry {
    /// Whether the built-in reader can page this.
    ///
    /// A Kepub is EPUB with the stock reader's
    /// own spans threaded through the markup: opening one as plain EPUB shows
    /// the spans rather than the book.
    #[must_use]
    pub const fn is_readable(&self) -> bool {
        self.on_card && self.kind != 6
    }
}

/// One audiobook the owner has on the reader.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AudioEntry {
    /// What to pass back as [`AudioSource::Library`] to play it. Opaque, and
    /// stable across listings.
    pub id: String,
    /// The file or folder name without its suffix: the best title there is
    /// without opening the book, which a listing never does.
    pub title: String,
    /// 1 MP3, 2 MPEG-4 (M4A, M4B), 3 Ogg Vorbis, 4 Ogg Opus, 5 FLAC, 6 WAV,
    /// 7 MP3Z. A folder of files is the kind of its first file.
    pub kind: u8,
    /// How many files make up the book: one for a file, and the folder's
    /// count for a folder.
    pub parts: u16,
    pub bytes: u64,
}

/// One chapter of a described audiobook.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AudioChapter {
    pub start_ms: u32,
    pub title: String,
}

/// What a prepared audio source says about itself. Every text is empty
/// when the book does not say.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AudioDetail {
    pub title: String,
    pub author: String,
    pub narrator: String,
    pub album: String,
    /// The codec, rate and channels as a short line, for a facts row.
    pub format: String,
    pub duration_ms: u32,
    /// In order of start. Empty for a book that has none.
    pub chapters: Vec<AudioChapter>,
    /// The cover as it was embedded, JPEG or PNG, or empty.
    pub cover: Vec<u8>,
}

impl AudioDetail {
    /// Whether every field is within what the wire carries.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        [&self.title, &self.author, &self.narrator, &self.album]
            .iter()
            .all(|text| text.len() <= MAX_AUDIO_TEXT_LEN)
            && self.format.len() <= MAX_AUDIO_TEXT_LEN
            && self.chapters.len() <= MAX_AUDIO_CHAPTERS
            && self
                .chapters
                .iter()
                .all(|chapter| chapter.title.len() <= MAX_AUDIO_CHAPTER_TITLE_LEN)
            && self.cover.len() <= MAX_AUDIO_COVER_BYTES
    }
}

fn valid_audio_entry(entry: &AudioEntry) -> bool {
    valid_library_id(&entry.id)
        && !entry.title.is_empty()
        && entry.title.len() <= MAX_LIBRARY_TITLE_LEN
        && AUDIO_KINDS.contains(&entry.kind)
        && entry.parts > 0
}

/// Application metadata safe to show to an unprivileged launcher or Store UI.
///
/// Download URLs, signatures and filesystem locations deliberately remain
/// runtime-owned. An application chooses an identity; it never chooses bytes
/// or a destination.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppInfo {
    pub id: String,
    pub title: String,
    pub label: String,
    pub summary: String,
    pub version: String,
    /// Oldest Cobalt platform release that can run this app package.
    pub minimum_cobalt_version: String,
    pub glyph: Glyph,
    pub capabilities: Vec<String>,
    /// The installed version when present. A different `version` means an
    /// update is available.
    pub installed_version: Option<String>,
}

impl AppInfo {
    #[must_use]
    pub const fn is_installed(&self) -> bool {
        self.installed_version.is_some()
    }

    #[must_use]
    pub fn has_update(&self) -> bool {
        self.installed_version
            .as_ref()
            .is_some_and(|installed| numeric_version_is_newer(&self.version, installed))
    }

    #[must_use]
    pub fn is_compatible_with(&self, cobalt_version: &str) -> bool {
        numeric_version_at_least(cobalt_version, &self.minimum_cobalt_version)
    }
}

fn numeric_version_at_least(current: &str, minimum: &str) -> bool {
    let (Some(mut current), Some(mut minimum)) =
        (numeric_version(current), numeric_version(minimum))
    else {
        return false;
    };
    let width = current.len().max(minimum.len());
    current.resize(width, 0);
    minimum.resize(width, 0);
    current >= minimum
}

fn numeric_version_is_newer(candidate: &str, installed: &str) -> bool {
    let (Some(mut candidate), Some(mut installed)) =
        (numeric_version(candidate), numeric_version(installed))
    else {
        return false;
    };
    let width = candidate.len().max(installed.len());
    candidate.resize(width, 0);
    installed.resize(width, 0);
    candidate > installed
}

fn numeric_version(version: &str) -> Option<Vec<u64>> {
    version
        .split('.')
        .map(|part| {
            if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
                None
            } else {
                part.parse().ok()
            }
        })
        .collect()
}

/// A source accepted by the runtime-owned audio player.
///
/// Shelf names are resolved inside the calling application's own shelf. A
/// stream is always HTTPS and carries no credentials, so an application can
/// neither escape its data root nor turn the player into a secret-bearing
/// request primitive. A library identifier is one a
/// [`DeviceResult::AudioLibrary`] listing handed out, so an application plays
/// what the owner put on the reader without ever naming a path.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AudioSource {
    Shelf(String),
    Stream(String),
    /// An audiobook the runtime listed, by the identifier it gave it.
    /// Requires [`AUDIOBOOK_VERSION`].
    Library(String),
}

/// Observable state of the runtime-owned audio transport.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum AudioPlaybackState {
    Idle = 1,
    Loading = 2,
    Ready = 3,
    Playing = 4,
    Paused = 5,
    Finished = 6,
}

impl TryFrom<u8> for AudioPlaybackState {
    type Error = ProtocolError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::Idle),
            2 => Ok(Self::Loading),
            3 => Ok(Self::Ready),
            4 => Ok(Self::Playing),
            5 => Ok(Self::Paused),
            6 => Ok(Self::Finished),
            _ => Err(ProtocolError::InvalidValue("audio playback state")),
        }
    }
}

/// A Bluetooth device discovered or remembered by the system controller.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BluetoothDevice {
    pub address: String,
    pub name: String,
    pub kind: BluetoothDeviceKind,
    pub paired: bool,
    pub connected: bool,
}

/// The device classes the settings UI can meaningfully distinguish.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum BluetoothDeviceKind {
    Audio = 1,
    Keyboard = 2,
    Input = 3,
    Other = 4,
}

impl TryFrom<u8> for BluetoothDeviceKind {
    type Error = ProtocolError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::Audio),
            2 => Ok(Self::Keyboard),
            3 => Ok(Self::Input),
            4 => Ok(Self::Other),
            _ => Err(ProtocolError::InvalidValue("Bluetooth device kind")),
        }
    }
}

/// A Wi-Fi network returned by a scan.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WifiNetwork {
    pub ssid: String,
    pub signal_dbm: i16,
    pub secured: bool,
    pub connected: bool,
}

/// Bounded failures from device services, storage and app transactions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum DeviceError {
    NotFound = 1,
    Authentication = 2,
    TimedOut = 3,
    Unreachable = 4,
    InvalidInput = 5,
    Backend = 6,
    /// Downloaded bytes did not match the digest they were promised under.
    Integrity = 7,
}

impl DeviceError {
    #[must_use]
    pub const fn describe(self) -> &'static str {
        match self {
            Self::NotFound => "the device or network was not found",
            Self::Authentication => "authentication failed",
            Self::TimedOut => "the request timed out",
            Self::Unreachable => "the device or network is unreachable",
            // Deliberately says nothing about addresses or credentials. This
            // variant is the general "what arrived was not usable" answer and
            // is returned for a malformed release archive and an expired
            // pairing as readily as for a bad network address. Naming the
            // radio here sent an owner whose platform update had failed to
            // look at their Wi-Fi settings, and gave whoever they reported it
            // to nothing to go on. What actually failed is traced at the site
            // that knows.
            Self::InvalidInput => "the data received was not usable",
            Self::Backend => "the reader could not complete the request",
            Self::Integrity => "the download did not match its published digest",
        }
    }
}

impl fmt::Display for DeviceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.describe())
    }
}

impl TryFrom<u8> for DeviceError {
    type Error = ProtocolError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::NotFound),
            2 => Ok(Self::Authentication),
            3 => Ok(Self::TimedOut),
            4 => Ok(Self::Unreachable),
            5 => Ok(Self::InvalidInput),
            6 => Ok(Self::Backend),
            7 => Ok(Self::Integrity),
            _ => Err(ProtocolError::InvalidValue("device error")),
        }
    }
}

/// Why a device request was refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum DenyReason {
    /// The application did not declare the capability in its manifest.
    NotDeclared = 1,
    /// The capability is declared but withheld because the battery is low.
    WithheldForBattery = 2,
    /// This runtime cannot do it on this hardware yet.
    Unsupported = 3,
    /// The request was well formed but outside what policy allows at all.
    PolicyRejected = 4,
    /// Another application currently owns this exclusive resource.
    Busy = 5,
}

impl DenyReason {
    #[must_use]
    pub fn describe(self) -> &'static str {
        match self {
            Self::NotDeclared => "the application did not declare this capability",
            Self::WithheldForBattery => "withheld because the battery is low",
            Self::Unsupported => "not supported by this runtime on this hardware",
            Self::PolicyRejected => "refused by system policy",
            Self::Busy => "another application holds this resource",
        }
    }
}

impl fmt::Display for DenyReason {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.describe())
    }
}

impl TryFrom<u8> for DenyReason {
    type Error = ProtocolError;

    fn try_from(value: u8) -> Result<Self, ProtocolError> {
        match value {
            1 => Ok(Self::NotDeclared),
            2 => Ok(Self::WithheldForBattery),
            3 => Ok(Self::Unsupported),
            4 => Ok(Self::PolicyRejected),
            5 => Ok(Self::Busy),
            _ => Err(ProtocolError::InvalidValue("deny reason")),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum LogLevel {
    Debug = 1,
    Info = 2,
    Warn = 3,
    Error = 4,
}

impl TryFrom<u8> for LogLevel {
    type Error = ProtocolError;

    fn try_from(value: u8) -> Result<Self, ProtocolError> {
        match value {
            1 => Ok(Self::Debug),
            2 => Ok(Self::Info),
            3 => Ok(Self::Warn),
            4 => Ok(Self::Error),
            _ => Err(ProtocolError::InvalidValue("log level")),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProtocolError {
    Truncated,
    BadMagic,
    UnsupportedVersion(u8),
    UnknownMessageType(u8),
    FrameTooLarge,
    LengthMismatch,
    InvalidUtf8,
    StringTooLarge,
    TooManyNodes,
    TooDeep,
    InvalidValue(&'static str),
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl std::error::Error for ProtocolError {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StreamError {
    Io(io::ErrorKind),
    Protocol(ProtocolError),
}

impl fmt::Display for StreamError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(kind) => write!(formatter, "stream I/O error: {kind}"),
            Self::Protocol(error) => write!(formatter, "protocol error: {error}"),
        }
    }
}

impl std::error::Error for StreamError {}

impl From<ProtocolError> for StreamError {
    fn from(error: ProtocolError) -> Self {
        Self::Protocol(error)
    }
}

impl From<io::Error> for StreamError {
    fn from(error: io::Error) -> Self {
        Self::Io(error.kind())
    }
}

/// # Errors
///
/// Returns an error when a message exceeds protocol limits.
#[allow(clippy::too_many_lines)]
pub fn encode(frame: &Frame) -> Result<Vec<u8>, ProtocolError> {
    if !accepted_version(frame.version) {
        return Err(ProtocolError::UnsupportedVersion(frame.version));
    }
    let (kind, payload_len) = encoded_message_layout(&frame.message, frame.version)?;
    let mut payload = Vec::with_capacity(payload_len);
    match &frame.message {
        Message::Hello { name } => {
            push_string(&mut payload, name)?;
        }
        Message::Welcome {
            width,
            height,
            pixels_per_inch,
            text_scale,
            colour_panel,
            plays_audio,
        } => {
            push_u16(&mut payload, *width);
            push_u16(&mut payload, *height);
            push_u16(&mut payload, *pixels_per_inch);
            payload.push(text_scale.wire_value());
            // After everything a protocol-16 application reads, and only for
            // one that reads further.
            if frame.version >= ACCENT_VERSION {
                payload.push(u8::from(*colour_panel));
            }
            if frame.version >= PLAYS_AUDIO_VERSION {
                payload.push(u8::from(*plays_audio));
            }
        }
        Message::SetScreen(screen) => {
            let mut count = 0;
            encode_screen(&mut payload, screen, 0, &mut count, frame.version)?;
        }
        Message::SetOrientation(orientation) => payload.push(*orientation as u8),
        Message::Action { action } => {
            push_u32(&mut payload, action.0);
        }
        Message::TextHold {
            action,
            context,
            start,
            end,
        } => {
            push_u32(&mut payload, action.0);
            push_u64(&mut payload, *context);
            push_u32(&mut payload, *start);
            push_u32(&mut payload, *end);
        }
        Message::TextSweep { action, sweep } => {
            push_u32(&mut payload, action.0);
            push_u64(&mut payload, sweep.start.context);
            push_u32(&mut payload, sweep.start.offset);
            push_u64(&mut payload, sweep.end.context);
            push_u32(&mut payload, sweep.end.offset);
        }
        Message::Log { level, message } => {
            payload.push(*level as u8);
            push_string(&mut payload, message)?;
        }
        Message::Exit => {}
        Message::Launch { name } => push_string(&mut payload, name)?,
        Message::DeviceRequest(request) => {
            encode_device_request(&mut payload, request, frame.version)?;
        }
        Message::DeviceResult(result) => {
            encode_device_result(&mut payload, result, frame.version)?;
        }
        Message::Spawn { .. } | Message::Cancel { .. } | Message::TaskOutcome { .. } => {
            encode_task_message(&mut payload, &frame.message)?;
        }
        Message::StoreRequest(request) => encode_store_request(&mut payload, request)?,
        Message::StoreResult(result) => encode_store_result(&mut payload, result)?,
        Message::ShellRequest(request) => encode_shell_request(&mut payload, request)?,
        Message::ShellEvent(event) => encode_shell_event(&mut payload, event)?,
        Message::PutPicture {
            handle,
            width,
            height,
            pixels,
            ..
        } => {
            push_u32(&mut payload, handle.0);
            push_u32(&mut payload, *width);
            push_u32(&mut payload, *height);
            payload.extend_from_slice(pixels);
        }
        Message::BeginPicture {
            handle,
            width,
            height,
            ..
        } => {
            push_u32(&mut payload, handle.0);
            push_u32(&mut payload, *width);
            push_u32(&mut payload, *height);
        }
        Message::PictureChunk {
            handle,
            offset,
            pixels,
        } => {
            push_u32(&mut payload, handle.0);
            push_u32(&mut payload, *offset);
            payload.extend_from_slice(pixels);
        }
        Message::CommitPicture { handle } | Message::DropPicture { handle } => {
            push_u32(&mut payload, handle.0);
        }
        Message::PutFont {
            handle,
            name,
            bytes,
        } => {
            push_u32(&mut payload, handle.0);
            push_string(&mut payload, name)?;
            payload.extend_from_slice(bytes);
        }
        Message::DropFont { handle } => push_u32(&mut payload, handle.0),
        Message::Notices(list) => notices::push_list(&mut payload, list, frame.version)?,
        Message::OpenDocument { id } => push_string(&mut payload, id)?,
        Message::PrepareSuspend { generation } => push_u64(&mut payload, *generation),
        Message::ScheduledWake { occurrence } => push_u64(&mut payload, *occurrence),
        Message::Resume { generation, reason } => {
            push_u64(&mut payload, *generation);
            payload.push(*reason as u8);
        }
        Message::SuspendReady { generation, ready } => {
            push_u64(&mut payload, *generation);
            payload.push(u8::from(*ready));
        }
        Message::Lifecycle(state) => payload.push(match state {
            Lifecycle::Foreground => 0,
            Lifecycle::Background => 1,
        }),
        Message::CoverChanged { magnet_present } => payload.push(u8::from(*magnet_present)),
        Message::PageTurn { forward } => payload.push(u8::from(*forward)),
        Message::Key(press) => keys::push(&mut payload, press),
        Message::ListenForKeys { listening } => payload.push(u8::from(*listening)),
        Message::WatchOrientation { watching } => payload.push(u8::from(*watching)),
        // Zero for a reader that has not said, then the orientation's own
        // wire value plus one.
        Message::Held { orientation } => payload.push(orientation.map_or(0, |held| held as u8 + 1)),
        Message::TurnSideways { turn } => payload.push(match turn {
            LandscapeTurn::Clockwise => 0,
            LandscapeTurn::CounterClockwise => 1,
        }),
    }
    debug_assert_eq!(payload.len(), payload_len);
    let mut bytes = Vec::with_capacity(HEADER_LEN + payload.len());
    bytes.extend_from_slice(&MAGIC);
    bytes.push(frame.version);
    bytes.push(kind);
    let payload_len = u32::try_from(payload.len()).map_err(|_| ProtocolError::FrameTooLarge)?;
    bytes.extend_from_slice(&payload_len.to_be_bytes());
    bytes.extend_from_slice(&frame.request_id.to_be_bytes());
    bytes.extend_from_slice(&payload);
    Ok(bytes)
}

/// Writes a credential, or the absence of one.
///
/// Shared by fetch and post so the two cannot drift: a tag written by one and
/// read by the other is how a credential turns into a header nobody meant.
/// Tags are appended rather than inserted, so an older runtime meeting a newer
/// one refuses what it does not know instead of guessing.
fn push_credential(
    payload: &mut Vec<u8>,
    credential: Option<&Credential>,
) -> Result<(), ProtocolError> {
    match credential {
        None => payload.push(0),
        Some(credential) => match &credential.header {
            SecretHeader::Bearer => {
                payload.push(1);
                push_string(payload, &credential.secret)?;
            }
            SecretHeader::Named(name) => {
                payload.push(2);
                push_string(payload, name)?;
                push_string(payload, &credential.secret)?;
            }
            SecretHeader::Basic => {
                payload.push(3);
                push_string(payload, &credential.secret)?;
            }
        },
    }
    Ok(())
}

/// Reads a credential back, refusing a tag it does not know.
fn take_credential(reader: &mut Reader<'_>) -> Result<Option<Credential>, ProtocolError> {
    let credential = match reader.u8()? {
        0 => None,
        1 => Some(Credential::bearer(reader.string()?)),
        2 => {
            let header = reader.string()?;
            Some(Credential::in_header(reader.string()?, header))
        }
        3 => Some(Credential::basic(reader.string()?)),
        _ => return Err(ProtocolError::InvalidValue("credential")),
    };
    if credential
        .as_ref()
        .is_some_and(|credential| !credential.is_well_formed())
    {
        return Err(ProtocolError::InvalidValue("credential"));
    }
    Ok(credential)
}

fn push_headers(payload: &mut Vec<u8>, headers: &[Header]) -> Result<(), ProtocolError> {
    payload.push(
        u8::try_from(headers.len()).map_err(|_| ProtocolError::InvalidValue("too many headers"))?,
    );
    for header in headers {
        push_string(payload, &header.name)?;
        push_string(payload, &header.value)?;
    }
    Ok(())
}

fn encode_work(payload: &mut Vec<u8>, work: &Task) -> Result<(), ProtocolError> {
    match work {
        Task::Fetch {
            url,
            offset,
            max_bytes,
            credential,
            headers,
        } => {
            payload.push(0);
            push_string(payload, url)?;
            push_u32(payload, *offset);
            push_u32(payload, *max_bytes);
            push_credential(payload, credential.as_ref())?;
            push_headers(payload, headers)?;
        }
        Task::PdfPage {
            id,
            shelf,
            page,
            width,
            height,
            colour,
            ..
        }
        | Task::PdfRegion {
            id,
            shelf,
            page,
            width,
            height,
            colour,
            ..
        } => {
            payload.push(if matches!(work, Task::PdfPage { .. }) {
                5
            } else {
                6
            });
            push_string(payload, id)?;
            payload.push(u8::from(*shelf));
            push_u32(payload, *page);
            push_u16(payload, *width);
            push_u16(payload, *height);
            match work {
                Task::PdfPage { pane, .. } => payload.push(*pane),
                Task::PdfRegion { edges, .. } => {
                    for edge in edges {
                        push_u16(payload, *edge);
                    }
                }
                _ => unreachable!(),
            }
            payload.push(u8::from(*colour));
        }
        Task::ReadFile { path } => {
            payload.push(1);
            push_string(payload, path)?;
        }
        Task::Sleep { seconds } => {
            payload.push(2);
            push_u32(payload, *seconds);
        }
        Task::Post {
            url,
            body,
            content_type,
            credential,
            headers,
            max_bytes,
        }
        | Task::Update {
            url,
            body,
            content_type,
            credential,
            headers,
            max_bytes,
            ..
        } => {
            if let Task::Update { method, .. } = work {
                payload.push(4);
                payload.push(match method {
                    UpdateMethod::Put => 0,
                    UpdateMethod::Patch => 1,
                });
            } else {
                payload.push(3);
            }
            push_string(payload, url)?;
            push_long_string(payload, body)?;
            push_string(payload, content_type)?;
            push_credential(payload, credential.as_ref())?;
            push_headers(payload, headers)?;
            push_u32(payload, *max_bytes);
        }
    }
    Ok(())
}

fn encode_task_message(payload: &mut Vec<u8>, message: &Message) -> Result<(), ProtocolError> {
    match message {
        Message::Spawn { task, work } => {
            push_u32(payload, task.0);
            encode_work(payload, work)?;
        }
        Message::Cancel { task } => push_u32(payload, task.0),
        Message::TaskOutcome { task, outcome } => {
            push_u32(payload, task.0);
            match outcome {
                TaskOutcome::Completed(bytes) => {
                    payload.push(0);
                    push_u32(
                        payload,
                        u32::try_from(bytes.len()).map_err(|_| ProtocolError::FrameTooLarge)?,
                    );
                    payload.extend_from_slice(bytes);
                }
                TaskOutcome::Failed(error) => {
                    payload.push(1);
                    encode_task_error(payload, *error);
                }
                TaskOutcome::Cancelled => payload.push(2),
            }
        }
        _ => unreachable!("only task messages reach here"),
    }
    Ok(())
}

fn encode_store_request(
    payload: &mut Vec<u8>,
    request: &StoreRequest,
) -> Result<(), ProtocolError> {
    match request {
        StoreRequest::Save { key, value } => {
            payload.push(0);
            push_string(payload, key)?;
            push_u32(
                payload,
                u32::try_from(value.len()).map_err(|_| ProtocolError::FrameTooLarge)?,
            );
            payload.extend_from_slice(value);
        }
        StoreRequest::Load { key } => {
            payload.push(1);
            push_string(payload, key)?;
        }
        StoreRequest::Forget { key } => {
            payload.push(2);
            push_string(payload, key)?;
        }
        StoreRequest::List => payload.push(3),
        StoreRequest::ShelfWrite {
            name,
            offset,
            bytes,
            last,
        } => {
            payload.push(4);
            push_string(payload, name)?;
            push_u32(payload, *offset);
            payload.push(u8::from(*last));
            push_u32(
                payload,
                u32::try_from(bytes.len()).map_err(|_| ProtocolError::FrameTooLarge)?,
            );
            payload.extend_from_slice(bytes);
        }
        StoreRequest::ShelfRead {
            name,
            offset,
            length,
        } => {
            payload.push(5);
            push_string(payload, name)?;
            push_u32(payload, *offset);
            push_u32(payload, *length);
        }
        StoreRequest::ShelfRemove { name } => {
            payload.push(6);
            push_string(payload, name)?;
        }
        StoreRequest::ShelfList => payload.push(7),
    }
    Ok(())
}

fn encode_store_result(payload: &mut Vec<u8>, result: &StoreResult) -> Result<(), ProtocolError> {
    match result {
        StoreResult::Saved { key } => {
            payload.push(0);
            push_string(payload, key)?;
        }
        StoreResult::Loaded { key, value } => {
            payload.push(1);
            push_string(payload, key)?;
            match value {
                Some(value) => {
                    payload.push(1);
                    push_u32(
                        payload,
                        u32::try_from(value.len()).map_err(|_| ProtocolError::FrameTooLarge)?,
                    );
                    payload.extend_from_slice(value);
                }
                None => payload.push(0),
            }
        }
        StoreResult::Forgotten { key } => {
            payload.push(2);
            push_string(payload, key)?;
        }
        StoreResult::Keys(keys) => {
            payload.push(3);
            push_u16(
                payload,
                u16::try_from(keys.len()).map_err(|_| ProtocolError::FrameTooLarge)?,
            );
            for key in keys {
                push_string(payload, key)?;
            }
        }
        StoreResult::Denied(error) => {
            payload.push(4);
            payload.push(*error as u8);
        }
        StoreResult::ShelfWritten { name, size } => {
            payload.push(5);
            push_string(payload, name)?;
            push_u32(payload, *size);
        }
        StoreResult::ShelfRead {
            name,
            offset,
            bytes,
            size,
        } => {
            payload.push(6);
            push_string(payload, name)?;
            push_u32(payload, *offset);
            push_u32(payload, *size);
            push_u32(
                payload,
                u32::try_from(bytes.len()).map_err(|_| ProtocolError::FrameTooLarge)?,
            );
            payload.extend_from_slice(bytes);
        }
        StoreResult::ShelfRemoved { name } => {
            payload.push(7);
            push_string(payload, name)?;
        }
        StoreResult::Shelf(blobs) => {
            payload.push(8);
            push_u16(
                payload,
                u16::try_from(blobs.len()).map_err(|_| ProtocolError::FrameTooLarge)?,
            );
            for (name, size) in blobs {
                push_string(payload, name)?;
                push_u32(payload, *size);
            }
        }
    }
    Ok(())
}

fn encode_shell_request(
    payload: &mut Vec<u8>,
    request: &ShellRequest,
) -> Result<(), ProtocolError> {
    match request {
        ShellRequest::Open { columns, rows } => {
            payload.push(0);
            push_u16(payload, *columns);
            push_u16(payload, *rows);
        }
        ShellRequest::Input(bytes) => {
            payload.push(1);
            push_shell_bytes(payload, bytes)?;
        }
        ShellRequest::Resize { columns, rows } => {
            payload.push(2);
            push_u16(payload, *columns);
            push_u16(payload, *rows);
        }
        ShellRequest::Close => payload.push(3),
    }
    Ok(())
}

fn encode_shell_event(payload: &mut Vec<u8>, event: &ShellEvent) -> Result<(), ProtocolError> {
    match event {
        ShellEvent::Opened => payload.push(0),
        ShellEvent::Output(bytes) => {
            payload.push(1);
            push_shell_bytes(payload, bytes)?;
        }
        ShellEvent::Closed { status } => {
            payload.push(2);
            // Two's complement, both ways, rather than a cast: an exit status
            // is signed and a cast that clips it would report a killed program
            // as a successful one.
            push_u32(payload, u32::from_ne_bytes(status.to_ne_bytes()));
        }
        ShellEvent::Refused(error) => {
            payload.push(3);
            payload.push(*error as u8);
        }
    }
    Ok(())
}

fn push_shell_bytes(payload: &mut Vec<u8>, bytes: &[u8]) -> Result<(), ProtocolError> {
    if bytes.len() > MAX_SHELL_CHUNK {
        return Err(ProtocolError::FrameTooLarge);
    }
    push_u16(
        payload,
        u16::try_from(bytes.len()).map_err(|_| ProtocolError::FrameTooLarge)?,
    );
    payload.extend_from_slice(bytes);
    Ok(())
}

fn read_shell_bytes(reader: &mut Reader) -> Result<Vec<u8>, ProtocolError> {
    let length = usize::from(reader.u16()?);
    if length > MAX_SHELL_CHUNK {
        return Err(ProtocolError::FrameTooLarge);
    }
    Ok(reader.take(length)?.to_vec())
}

fn shell_request_len(request: &ShellRequest) -> Result<usize, ProtocolError> {
    Ok(match request {
        ShellRequest::Open { .. } | ShellRequest::Resize { .. } => 5,
        ShellRequest::Input(bytes) => shell_chunk_len(bytes)?,
        ShellRequest::Close => 1,
    })
}

fn shell_event_len(event: &ShellEvent) -> Result<usize, ProtocolError> {
    Ok(match event {
        ShellEvent::Opened => 1,
        ShellEvent::Output(bytes) => shell_chunk_len(bytes)?,
        ShellEvent::Closed { .. } => 5,
        ShellEvent::Refused(_) => 2,
    })
}

fn shell_chunk_len(bytes: &[u8]) -> Result<usize, ProtocolError> {
    if bytes.len() > MAX_SHELL_CHUNK {
        return Err(ProtocolError::FrameTooLarge);
    }
    Ok(3 + bytes.len())
}

/// How many bytes one [`Task`] encodes to, identifier and tag included.
fn encoded_task_len(work: &Task) -> Result<usize, ProtocolError> {
    // Four bytes of task identifier and one tag byte. This was six, which made
    // every spawned task claim one byte more than it encodes to, and the debug
    // assertion at the end of `encode` turned that into a panic the moment an
    // application asked for a download, so no application that fetches
    // anything could be opened in the simulator at all.
    let mut length = 5;
    if matches!(work, Task::Update { .. }) {
        add_encoded_len(&mut length, 1)?;
    }
    match work {
        Task::Fetch {
            url,
            credential,
            headers,
            ..
        } => {
            // Refused here rather than stripped silently, for the same reason
            // as `Post`: a request that quietly loses the header an API
            // requires (`Accept`, say) fails at the far end with an error the
            // author cannot connect to anything they wrote.
            if headers.len() > MAX_HEADERS || headers.iter().any(|header| !header.is_well_formed())
            {
                return Err(ProtocolError::InvalidValue("request header"));
            }
            if credential
                .as_ref()
                .is_some_and(|credential| !credential.is_well_formed())
            {
                return Err(ProtocolError::InvalidValue("credential"));
            }
            // Nine for the offset, the ceiling and the header count, and one
            // more for the credential's own tag.
            add_encoded_len(&mut length, 10)?;
            add_encoded_len(&mut length, encoded_string_len(url)?)?;
            if let Some(credential) = credential {
                add_encoded_len(&mut length, encoded_string_len(&credential.secret)?)?;
                if let SecretHeader::Named(name) = &credential.header {
                    add_encoded_len(&mut length, encoded_string_len(name)?)?;
                }
            }
            for header in headers {
                add_encoded_len(&mut length, encoded_string_len(&header.name)?)?;
                add_encoded_len(&mut length, encoded_string_len(&header.value)?)?;
            }
        }
        Task::ReadFile { path } => {
            add_encoded_len(&mut length, encoded_string_len(path)?)?;
        }
        Task::PdfPage { id, .. } | Task::PdfRegion { id, .. } => {
            if !work.is_sendable() {
                return Err(ProtocolError::InvalidValue("PDF page"));
            }
            let fields = if matches!(work, Task::PdfPage { .. }) {
                11
            } else {
                18
            };
            add_encoded_len(&mut length, encoded_string_len(id)? + fields)?;
        }
        Task::Sleep { .. } => add_encoded_len(&mut length, 4)?,
        Task::Post {
            url,
            body,
            content_type,
            credential,
            headers,
            ..
        }
        | Task::Update {
            url,
            body,
            content_type,
            credential,
            headers,
            ..
        } => {
            // Refused here rather than stripped silently. A request that
            // quietly loses the header an API requires fails at the far end
            // with an error the author cannot connect to anything they wrote.
            if headers.len() > MAX_HEADERS || headers.iter().any(|header| !header.is_well_formed())
            {
                return Err(ProtocolError::InvalidValue("request header"));
            }
            if credential
                .as_ref()
                .is_some_and(|credential| !credential.is_well_formed())
            {
                return Err(ProtocolError::InvalidValue("credential"));
            }
            add_encoded_len(&mut length, 6)?;
            add_encoded_len(&mut length, encoded_string_len(url)?)?;
            add_encoded_len(&mut length, encoded_body_len(body)?)?;
            add_encoded_len(&mut length, encoded_string_len(content_type)?)?;
            if let Some(credential) = credential {
                add_encoded_len(&mut length, encoded_string_len(&credential.secret)?)?;
                if let SecretHeader::Named(name) = &credential.header {
                    add_encoded_len(&mut length, encoded_string_len(name)?)?;
                }
            }
            for header in headers {
                add_encoded_len(&mut length, encoded_string_len(&header.name)?)?;
                add_encoded_len(&mut length, encoded_string_len(&header.value)?)?;
            }
        }
    }
    Ok(length)
}

fn put_picture_layout(
    width: u32,
    height: u32,
    format: PictureFormat,
    pixels: &[u8],
) -> Result<(u8, usize), ProtocolError> {
    // The declared size and the bytes must agree before anything is
    // allocated on the strength of either, or a decoder reading by
    // dimension would run off the end of a short payload.
    let expected = picture_len(width, height, format)?;
    if expected != pixels.len() {
        return Err(ProtocolError::InvalidValue("picture size"));
    }
    if pixels.len() > MAX_INLINE_PICTURE_BYTES {
        return Err(ProtocolError::FrameTooLarge);
    }
    Ok((put_picture_tag(format), 12 + pixels.len()))
}

fn begin_picture_layout(
    width: u32,
    height: u32,
    format: PictureFormat,
) -> Result<(u8, usize), ProtocolError> {
    let expected = picture_len(width, height, format)?;
    if expected == 0 || expected > MAX_PICTURE_BYTES {
        return Err(ProtocolError::FrameTooLarge);
    }
    Ok((begin_picture_tag(format), 12))
}

fn task_layout(work: &Task, version: u8) -> Result<(u8, usize), ProtocolError> {
    if matches!(work, Task::PdfRegion { .. }) && version < PDF_REGION_VERSION {
        return Err(ProtocolError::UnsupportedVersion(version));
    }
    if matches!(work, Task::PdfPage { .. }) && version < PDF_VERSION {
        return Err(ProtocolError::UnsupportedVersion(version));
    }
    if matches!(work, Task::Update { .. }) && version < UPDATE_TASK_VERSION {
        return Err(ProtocolError::UnsupportedVersion(version));
    }
    Ok((9, encoded_task_len(work)?))
}

fn encoded_message_layout(message: &Message, version: u8) -> Result<(u8, usize), ProtocolError> {
    match message {
        Message::Hello { name } => Ok((1, encoded_string_len(name)?)),
        Message::Welcome { .. } => Ok((
            2,
            7 + usize::from(version >= ACCENT_VERSION)
                + usize::from(version >= PLAYS_AUDIO_VERSION),
        )),
        Message::SetScreen(screen) => {
            let mut count = 0;
            Ok((3, encoded_screen_len(screen, 0, &mut count, version)?))
        }
        Message::SetOrientation(_) => orientation_layout(version),
        Message::Action { .. } => Ok((4, 4)),
        Message::TextHold { .. } | Message::TextSweep { .. } => text_layout(message, version),
        Message::Log { message, .. } => {
            let mut length = 1;
            add_encoded_len(&mut length, encoded_string_len(message)?)?;
            Ok((5, length))
        }
        Message::Exit => Ok((6, 0)),
        Message::Launch { name } => {
            let mut length = 0;
            add_encoded_len(&mut length, encoded_string_len(name)?)?;
            Ok((12, length))
        }
        Message::DeviceRequest(request) => Ok((7, device_request_len(request, version)?)),
        Message::DeviceResult(result) => Ok((8, device_result_len(result, version)?)),
        Message::Spawn { work, .. } => task_layout(work, version),
        Message::Cancel { .. } => Ok((10, 4)),
        Message::TaskOutcome { outcome, .. } => Ok((11, task_outcome_len(outcome)?)),
        Message::StoreRequest(request) => Ok((13, store_request_len(request)?)),
        Message::StoreResult(result) => Ok((14, store_result_len(result)?)),
        Message::Lifecycle(_) => Ok((15, 1)),
        Message::PrepareSuspend { generation } => suspend_layout(37, 8, *generation, version),
        Message::SuspendReady { generation, .. } => suspend_layout(38, 9, *generation, version),
        Message::Resume { generation, .. } => suspend_layout(39, 9, *generation, version),
        Message::ScheduledWake { occurrence } => suspend_layout(40, 8, *occurrence, version),
        Message::ShellRequest(request) => Ok((16, shell_request_len(request)?)),
        Message::ShellEvent(event) => Ok((17, shell_event_len(event)?)),
        Message::PutPicture {
            width,
            height,
            format,
            pixels,
            ..
        } => put_picture_layout(*width, *height, *format, pixels),
        Message::DropPicture { .. } => Ok((19, 4)),
        Message::BeginPicture {
            width,
            height,
            format,
            ..
        } => begin_picture_layout(*width, *height, *format),
        Message::PictureChunk { offset, pixels, .. } => {
            if pixels.is_empty()
                || pixels.len() > MAX_PICTURE_CHUNK_BYTES
                || usize::try_from(*offset)
                    .ok()
                    .and_then(|offset| offset.checked_add(pixels.len()))
                    .is_none_or(|end| end > MAX_PICTURE_BYTES)
            {
                return Err(ProtocolError::FrameTooLarge);
            }
            Ok((21, 8 + pixels.len()))
        }
        Message::CommitPicture { .. } => Ok((22, 4)),
        Message::CoverChanged { .. } => Ok((23, 1)),
        Message::PageTurn { .. } => Ok((27, 1)),
        Message::PutFont { name, bytes, .. } => {
            if bytes.is_empty() || bytes.len() > MAX_FONT_BYTES {
                return Err(ProtocolError::FrameTooLarge);
            }
            let mut length = 4;
            add_encoded_len(&mut length, encoded_string_len(name)?)?;
            add_encoded_len(&mut length, bytes.len())?;
            Ok((24, length))
        }
        Message::DropFont { .. } => Ok((25, 4)),
        Message::Notices(_) | Message::OpenDocument { .. } if version < NOTICES_VERSION => {
            Err(ProtocolError::UnsupportedVersion(version))
        }
        Message::OpenDocument { id } => {
            if !valid_library_id(id) {
                return Err(ProtocolError::InvalidValue("library id"));
            }
            Ok((42, encoded_string_len(id)?))
        }
        Message::Notices(list) => Ok((41, notices::encoded_len(list, version)?)),
        Message::Key(_)
        | Message::ListenForKeys { .. }
        | Message::WatchOrientation { .. }
        | Message::Held { .. }
        | Message::TurnSideways { .. } => asked_for_layout(message, version),
    }
}

/// The tag and length of the messages naming words under a held finger: the
/// one word it rested on, or the run it was drawn across, which exists only
/// from [`SWEEP_VERSION`].
fn text_layout(message: &Message, version: u8) -> Result<(u8, usize), ProtocolError> {
    match message {
        Message::TextSweep { sweep, .. } => {
            if version < SWEEP_VERSION {
                return Err(ProtocolError::UnsupportedVersion(version));
            }
            if !sweep.is_valid() {
                return Err(ProtocolError::InvalidValue("text sweep range"));
            }
            Ok((48, 28))
        }
        Message::TextHold { start, end, .. } if start >= end => {
            Err(ProtocolError::InvalidValue("text hold range"))
        }
        _ => Ok((26, 20)),
    }
}

/// The tag and length of the messages about a keyboard and about how the
/// reader is held: what an application asks to be told, the telling, and
/// which way a sideways page lies. They exist only from [`KEYBOARD_VERSION`],
/// [`HOLD_VERSION`] and [`SIDEWAYS_TURN_VERSION`], which are the same
/// protocol.
fn asked_for_layout(message: &Message, version: u8) -> Result<(u8, usize), ProtocolError> {
    if version
        < KEYBOARD_VERSION
            .min(HOLD_VERSION)
            .min(SIDEWAYS_TURN_VERSION)
    {
        return Err(ProtocolError::UnsupportedVersion(version));
    }
    match message {
        Message::Key(press) => Ok((43, keys::encoded_len(press)?)),
        Message::ListenForKeys { .. } => Ok((44, 1)),
        Message::WatchOrientation { .. } => Ok((45, 1)),
        Message::TurnSideways { .. } => Ok((47, 1)),
        _ => Ok((46, 1)),
    }
}

fn suspend_layout(
    tag: u8,
    bytes: usize,
    generation: u64,
    version: u8,
) -> Result<(u8, usize), ProtocolError> {
    if version < SUSPEND_VERSION || generation == 0 {
        return Err(ProtocolError::InvalidValue(
            "protocol 14 suspend generation",
        ));
    }
    Ok((tag, bytes))
}

/// What a completed task's payload has in front of its bytes: which task, that
/// it was completed, and how many there are.
const ANSWER_HEAD: usize = 9;

/// The tag of the frame that carries a task's outcome.
const TASK_OUTCOME: u8 = 11;

/// The most the payload of a frame with this tag may hold.
const fn payload_limit(tag: u8) -> usize {
    if tag == TASK_OUTCOME {
        ANSWER_HEAD + MAX_LARGE_ANSWER as usize
    } else {
        MAX_FRAME_LEN
    }
}

fn task_outcome_len(outcome: &TaskOutcome) -> Result<usize, ProtocolError> {
    let mut length = 5;
    match outcome {
        TaskOutcome::Completed(bytes) => {
            // Longer than any other frame may be. The runtime sends more than
            // `MAX_TASK_BYTES` only to an application that has asked for it.
            if bytes.len() > MAX_LARGE_ANSWER as usize {
                return Err(ProtocolError::FrameTooLarge);
            }
            return Ok(ANSWER_HEAD + bytes.len());
        }
        TaskOutcome::Failed(error) => {
            add_encoded_len(&mut length, encoded_task_error_len(*error))?;
        }
        TaskOutcome::Cancelled => {}
    }
    Ok(length)
}

fn orientation_layout(version: u8) -> Result<(u8, usize), ProtocolError> {
    if version < FOLIO_VERSION {
        Err(ProtocolError::InvalidValue("protocol 12 orientation"))
    } else {
        Ok((36, 1))
    }
}

fn picture_len(width: u32, height: u32, format: PictureFormat) -> Result<usize, ProtocolError> {
    format
        .byte_len(width, height)
        .ok_or(ProtocolError::FrameTooLarge)
}

/// Grey pictures keep the tag they have always had; colour ones take a tag of
/// their own, so an older runtime refuses the frame instead of reading three
/// bytes a pixel as one.
const fn put_picture_tag(format: PictureFormat) -> u8 {
    match format {
        PictureFormat::Grey => 18,
        PictureFormat::Rgb => 28,
    }
}

const fn begin_picture_tag(format: PictureFormat) -> u8 {
    match format {
        PictureFormat::Grey => 20,
        PictureFormat::Rgb => 29,
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "one explicit bounded request tag table"
)]
fn encode_device_request(
    output: &mut Vec<u8>,
    request: &DeviceRequest,
    version: u8,
) -> Result<(), ProtocolError> {
    match request {
        DeviceRequest::ReadBattery => fixed_device_request(output, 1, 0),
        DeviceRequest::ReadBatteryDetail => output.push(29),
        DeviceRequest::ReadCover => output.push(30),
        DeviceRequest::HoldWifi { seconds } => fixed_device_request(output, 2, *seconds),
        DeviceRequest::ReleaseWifi => fixed_device_request(output, 3, 0),
        DeviceRequest::KeepAwake { seconds } => fixed_device_request(output, 4, *seconds),
        DeviceRequest::AllowSleep => fixed_device_request(output, 5, 0),
        DeviceRequest::ScheduleWake { seconds } => fixed_device_request(output, 6, *seconds),
        DeviceRequest::CancelWake => fixed_device_request(output, 7, 0),
        DeviceRequest::SetFrontlight { percent } => {
            fixed_device_request(output, 8, u32::from(*percent));
        }
        DeviceRequest::ReadFrontlight => fixed_device_request(output, 9, 0),
        DeviceRequest::ReadWarmth | DeviceRequest::SetWarmth { .. } if version < WARMTH_VERSION => {
            return Err(ProtocolError::UnsupportedVersion(version));
        }
        DeviceRequest::ReadWarmth => output.push(64),
        DeviceRequest::ReturnToReader if version < RETURN_TO_READER_VERSION => {
            return Err(ProtocolError::UnsupportedVersion(version));
        }
        DeviceRequest::ReturnToReader => output.push(66),
        DeviceRequest::SetWarmth { percent } if *percent <= 100 => {
            output.extend_from_slice(&[65, *percent]);
        }
        DeviceRequest::SetWarmth { .. } => {
            return Err(ProtocolError::InvalidValue("warmth percent"));
        }
        DeviceRequest::ReadBluetooth => output.push(10),
        DeviceRequest::SetBluetooth { enabled } => {
            output.extend_from_slice(&[11, u8::from(*enabled)]);
        }
        DeviceRequest::ScanBluetooth => output.push(12),
        DeviceRequest::PairBluetooth { address } => {
            output.push(13);
            push_radio_string(output, address)?;
        }
        DeviceRequest::ConnectBluetooth { address } => {
            output.push(14);
            push_radio_string(output, address)?;
        }
        DeviceRequest::DisconnectBluetooth { address } => {
            output.push(15);
            push_radio_string(output, address)?;
        }
        DeviceRequest::ForgetBluetooth { address } => {
            output.push(16);
            push_radio_string(output, address)?;
        }
        DeviceRequest::ReadWifi => output.push(17),
        DeviceRequest::SetWifi { enabled } => {
            output.extend_from_slice(&[18, u8::from(*enabled)]);
        }
        DeviceRequest::ScanWifi => output.push(19),
        DeviceRequest::JoinWifi { ssid, password } => {
            if ssid.is_empty()
                || ssid.len() > 32
                || !(password.is_empty() || (8..=63).contains(&password.len()))
            {
                return Err(ProtocolError::InvalidValue("Wi-Fi credentials"));
            }
            output.push(20);
            push_radio_string(output, ssid)?;
            push_radio_string(output, password)?;
        }
        DeviceRequest::DisconnectWifi => output.push(21),
        DeviceRequest::ReadAudio => output.push(22),
        DeviceRequest::LoadAudio { source } => match source {
            AudioSource::Shelf(name) if is_valid_key(name) => {
                output.push(23);
                output.push(1);
                push_string(output, name)?;
            }
            AudioSource::Stream(url) if url.starts_with("https://") && url.len() <= MAX_URL_LEN => {
                output.push(23);
                output.push(2);
                push_string(output, url)?;
            }
            // A tag of its own rather than a third source byte under tag 23,
            // so a runtime from before audiobooks refuses the frame outright
            // instead of reading an identifier as something it is not.
            AudioSource::Library(id) if valid_library_id(id) => {
                output.push(54);
                push_string(output, id)?;
            }
            AudioSource::Shelf(_) | AudioSource::Stream(_) | AudioSource::Library(_) => {
                return Err(ProtocolError::InvalidValue("audio source"));
            }
        },
        DeviceRequest::PlayAudio => output.push(24),
        DeviceRequest::PauseAudio => output.push(25),
        DeviceRequest::SeekAudio { position_ms } => {
            fixed_device_request(output, 26, *position_ms);
        }
        DeviceRequest::StopAudio => output.push(27),
        DeviceRequest::SetAudioVolume { percent } if *percent <= 100 => {
            output.extend_from_slice(&[28, *percent]);
        }
        DeviceRequest::SetAudioVolume { .. } => {
            return Err(ProtocolError::InvalidValue("audio volume"));
        }
        DeviceRequest::Update { url, sha256 } => {
            if !url.starts_with("https://") || url.len() > MAX_URL_LEN {
                return Err(ProtocolError::InvalidValue("update url"));
            }
            if !is_hex_digest(sha256) {
                return Err(ProtocolError::InvalidValue("update digest"));
            }
            output.push(31);
            push_string(output, url)?;
            push_string(output, sha256)?;
        }
        DeviceRequest::ListInstalledApps => output.push(32),
        DeviceRequest::ReadAppCatalog => output.push(33),
        DeviceRequest::RefreshAppCatalog => output.push(34),
        DeviceRequest::InstallApp { id } if valid_app_id(id) => {
            output.push(35);
            push_string(output, id)?;
        }
        DeviceRequest::UninstallApp { id } if valid_app_id(id) => {
            output.push(36);
            push_string(output, id)?;
        }
        DeviceRequest::InstallApp { .. } | DeviceRequest::UninstallApp { .. } => {
            return Err(ProtocolError::InvalidValue("application id"));
        }
        DeviceRequest::LookupWord { word, language } => {
            validate_lookup(word, language.as_deref())?;
            output.push(37);
            push_string(output, word)?;
            push_optional_string(output, language.as_deref())?;
        }
        DeviceRequest::ReadAppInstall | DeviceRequest::StopAppInstall
            if version < APP_PROGRESS_VERSION =>
        {
            return Err(ProtocolError::UnsupportedVersion(version));
        }
        DeviceRequest::ReadAppInstall => output.push(67),
        DeviceRequest::StopAppInstall => output.push(68),
        DeviceRequest::ReadAppLink => output.push(38),
        DeviceRequest::BeginAppLink => output.push(39),
        DeviceRequest::PollAppLink => output.push(40),
        DeviceRequest::DisconnectAppLink => output.push(41),
        DeviceRequest::ReadIdentity => output.push(42),
        DeviceRequest::ReadAutoUpdate => output.push(43),
        DeviceRequest::SetAutoUpdate { cobalt, apps } => {
            output.extend_from_slice(&[44, radio_flags(*cobalt, *apps)]);
        }
        DeviceRequest::ReadUpdateChannel => output.push(45),
        DeviceRequest::ReadTimeZone | DeviceRequest::SetTimeZone { .. }
            if version < TIME_ZONE_VERSION =>
        {
            return Err(ProtocolError::UnsupportedVersion(version));
        }
        DeviceRequest::ReadTimeZone => output.push(61),
        DeviceRequest::SetTimeZone { zone } if zone.is_empty() || valid_time_zone(zone) => {
            output.push(62);
            push_string(output, zone)?;
        }
        DeviceRequest::SetTimeZone { .. } => {
            return Err(ProtocolError::InvalidValue("time zone"));
        }
        DeviceRequest::SetUpdateChannel { channel } => {
            output.extend_from_slice(&[46, channel.wire()]);
        }
        DeviceRequest::SetSecret { name, value }
            if version >= FOLIO_VERSION
                && valid_app_id(name)
                && !value.as_str().is_empty()
                && value.as_str().len() <= MAX_APP_SECRET_BYTES
                && !value.as_str().chars().any(char::is_control) =>
        {
            output.push(47);
            push_string(output, name)?;
            push_string(output, value.as_str())?;
        }
        DeviceRequest::SetSecret { .. } => {
            return Err(ProtocolError::InvalidValue("application secret"));
        }
        DeviceRequest::SetServerSecret {
            name,
            server,
            value,
        } if version >= SERVER_ACCOUNT_VERSION
            && valid_app_id(name)
            && valid_secret_server(server)
            && !value.as_str().is_empty()
            && value.as_str().len() <= MAX_APP_SECRET_BYTES
            && !value.as_str().chars().any(char::is_control) =>
        {
            output.push(50);
            push_string(output, name)?;
            push_string(output, server)?;
            push_string(output, value.as_str())?;
        }
        DeviceRequest::SetServerSecret { .. } => {
            return Err(ProtocolError::InvalidValue("server account"))
        }
        DeviceRequest::ListLibrary => output.push(48),
        DeviceRequest::ReadLibrary { id } if valid_library_id(id) => {
            output.push(49);
            push_string(output, id)?;
        }
        DeviceRequest::RemoveDocument { .. } if version < ARTICLES_VERSION => {
            return Err(ProtocolError::UnsupportedVersion(version));
        }
        DeviceRequest::RemoveDocument { id } if valid_library_id(id) => {
            output.push(60);
            push_string(output, id)?;
        }
        DeviceRequest::ReadLibrary { .. } | DeviceRequest::RemoveDocument { .. } => {
            return Err(ProtocolError::InvalidValue("library id"));
        }
        DeviceRequest::ReadLibraryRange { .. } if version < LIBRARY_RANGE_VERSION => {
            return Err(ProtocolError::UnsupportedVersion(version));
        }
        DeviceRequest::ReadLibraryRange { id, offset, length } => {
            if !valid_library_id(id) {
                return Err(ProtocolError::InvalidValue("library id"));
            }
            if !valid_library_range_length(*length) {
                return Err(ProtocolError::InvalidValue("library range"));
            }
            output.push(63);
            push_string(output, id)?;
            push_u32(output, *offset);
            push_u32(output, *length);
        }
        DeviceRequest::ListAudio => output.push(53),
        DeviceRequest::MarkNoticesRead
        | DeviceRequest::ClearNotices
        | DeviceRequest::OpenNotice { .. }
            if version < NOTICES_VERSION =>
        {
            return Err(ProtocolError::UnsupportedVersion(version));
        }
        DeviceRequest::MarkNoticesRead => output.push(57),
        DeviceRequest::ClearNotices => output.push(58),
        DeviceRequest::OpenNotice { id } => {
            output.push(59);
            push_u64(output, *id);
        }
        DeviceRequest::ReadAudioDetail => output.push(55),
        DeviceRequest::SetAudioSpeed { percent } => {
            output.push(56);
            push_u16(output, *percent);
        }
        DeviceRequest::CheckSecrets { names } if !names.is_empty() && valid_secret_names(names) => {
            output.push(51);
            output.push(u8::try_from(names.len()).map_err(|_| ProtocolError::FrameTooLarge)?);
            for name in names {
                push_string(output, name)?;
            }
        }
        DeviceRequest::CheckSecrets { .. } => {
            return Err(ProtocolError::InvalidValue("secret names"));
        }
        DeviceRequest::TypeText { .. } if version < TEXT_ENTRY_VERSION => {
            return Err(ProtocolError::UnsupportedVersion(version));
        }
        DeviceRequest::TypeText {
            prompt,
            hint,
            initial,
            submit,
            kind,
            save_as,
        } => {
            if !valid_text_request(prompt, hint, initial, submit, *kind, save_as.as_ref()) {
                return Err(ProtocolError::InvalidValue("text field"));
            }
            output.push(52);
            for text in [prompt, hint, initial, submit] {
                push_string(output, text)?;
            }
            output.push(encode_field_kind(*kind));
            match save_as {
                Some(target) => {
                    output.push(1);
                    push_string(output, &target.name)?;
                    push_optional_string(output, target.server.as_deref())?;
                    push_optional_string(output, target.username.as_deref())?;
                }
                None => output.push(0),
            }
        }
    }
    Ok(())
}

/// The largest credential that can be entered on the device keyboard.
///
/// CLI installation remains available for larger machine-generated material.
pub const MAX_APP_SECRET_BYTES: usize = 512;

/// The most credentials one presence check may ask about.
///
/// One application asks about every account its whole flow spends, which
/// is a handful; the bound keeps a listing frame small and is far above
/// the largest reviewed policy list.
pub const MAX_CHECKED_SECRETS: usize = 8;

/// Every name in one presence check or answer is a reviewed secret name.
fn valid_secret_names(names: &[String]) -> bool {
    names.len() <= MAX_CHECKED_SECRETS && names.iter().all(|name| valid_app_id(name))
}

/// A bounded server address without embedded account details or query tokens.
#[must_use]
pub fn valid_secret_server(server: &str) -> bool {
    server.starts_with("https://")
        && server.len() <= 512
        && !server.contains(['@', '?', '#', '\\'])
        && !server.chars().any(char::is_whitespace)
        && !server.chars().any(char::is_control)
}

/// Sixty-four lowercase hex characters: the only shape a SHA-256 hex digest
/// has. Checked at both ends of the wire, so a digest that cannot possibly
/// match anything is refused before a download is spent on it.
fn is_hex_digest(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Only the host chooses the handler. Never treat a URL as a program name.
pub const WEB_BROWSER: &str = "browser";

/// What begins the identifier in a [`Message::OpenDocument`] that names a
/// page of the application rather than a document. No document's identifier
/// begins so: each begins with the number of the folder it was found in.
pub const PLACE: &str = "place:";

/// Splits what a [`Message::Launch`] asks for into the application and the
/// page of it, for `books#shelf-library`. The page comes back as the
/// identifier the application is sent.
///
/// It goes as a document because every application there has been takes one
/// of those and leaves alone what it does not know. Anything that is not an
/// application and a page is given back whole, to be refused as it always
/// was.
#[must_use]
pub fn place_in(target: String) -> (String, Option<String>) {
    let named = |part: &str| {
        !part.is_empty()
            && part.len() <= 32
            && part
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    };
    // Trying a display opens exactly the same place, with a one-visit
    // request for a snapshot. Both names still have the usual bounds.
    match target.split_once('#') {
        Some((app, page)) if named(app) && page.strip_prefix("preview:").is_some_and(named) => {
            (app.to_owned(), Some(format!("{PLACE}{page}")))
        }
        Some((app, page)) if named(app) && named(page) => {
            (app.to_owned(), Some(format!("{PLACE}{page}")))
        }
        _ => (target, None),
    }
}

/// Recognise a bounded web destination. The browser parses the full URL
/// before navigating. Refuse credentials and ambiguous authorities here.
#[must_use]
pub fn is_web_url(target: &str) -> bool {
    let Some((scheme, rest)) = target.split_once("://") else {
        return false;
    };
    if target.len() > 4096
        || !(scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        || target.contains(|ch: char| ch.is_control() || ch.is_whitespace() || ch == '\\')
    {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    !authority.is_empty() && !authority.starts_with(':') && !authority.contains('@')
}

/// Whether an identity can select only one application-owned directory.
#[must_use]
pub fn valid_app_id(id: &str) -> bool {
    if id.is_empty() || id.len() > MAX_APP_ID_LEN {
        return false;
    }
    let bytes = id.as_bytes();
    bytes[0].is_ascii_lowercase()
        && bytes.last() != Some(&b'-')
        && !bytes.windows(2).any(|pair| pair == b"--")
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

fn fixed_device_request(output: &mut Vec<u8>, tag: u8, argument: u32) {
    output.push(tag);
    push_u32(output, argument);
}

fn device_request_len(request: &DeviceRequest, version: u8) -> Result<usize, ProtocolError> {
    let mut encoded = Vec::new();
    encode_device_request(&mut encoded, request, version)?;
    Ok(encoded.len())
}

fn device_result_len(result: &DeviceResult, version: u8) -> Result<usize, ProtocolError> {
    let mut encoded = Vec::new();
    encode_device_result(&mut encoded, result, version)?;
    Ok(encoded.len())
}

/// The gauge readings, written as a run of optional fields in a fixed order.
/// Encoder and decoder sit next to each other so the order stays one fact.
fn push_battery_detail(output: &mut Vec<u8>, detail: &BatteryDetail) -> Result<(), ProtocolError> {
    push_optional_u8(output, detail.percent);
    for text in [&detail.status, &detail.health, &detail.technology] {
        push_optional_string(output, text.as_deref())?;
    }
    for value in [
        detail.decidegrees,
        detail.microvolts,
        detail.microamps,
        detail.charge_now,
        detail.charge_full,
        detail.charge_full_design,
    ] {
        push_optional_i32(output, value);
    }
    Ok(())
}

fn battery_detail(reader: &mut Reader<'_>) -> Result<BatteryDetail, ProtocolError> {
    let percent = reader.optional_u8()?;
    if percent.is_some_and(|percent| percent > 100) {
        return Err(ProtocolError::InvalidValue("battery percent"));
    }
    Ok(BatteryDetail {
        percent,
        status: reader.optional_string()?,
        health: reader.optional_string()?,
        technology: reader.optional_string()?,
        decidegrees: reader.optional_i32()?,
        microvolts: reader.optional_i32()?,
        microamps: reader.optional_i32()?,
        charge_now: reader.optional_i32()?,
        charge_full: reader.optional_i32()?,
        charge_full_design: reader.optional_i32()?,
    })
}

fn push_identity(output: &mut Vec<u8>, identity: &DeviceIdentity) -> Result<(), ProtocolError> {
    validate_identity(identity)?;
    for text in [
        &identity.profile_id,
        &identity.model,
        &identity.firmware,
        &identity.kernel,
        &identity.runtime_version,
    ] {
        push_string(output, text)?;
    }
    push_u16(output, identity.device_code);
    push_u32(output, identity.panel_width);
    push_u32(output, identity.panel_height);
    Ok(())
}

fn identity(reader: &mut Reader<'_>) -> Result<DeviceIdentity, ProtocolError> {
    let identity = DeviceIdentity {
        profile_id: reader.string()?,
        model: reader.string()?,
        firmware: reader.string()?,
        kernel: reader.string()?,
        runtime_version: reader.string()?,
        device_code: reader.u16()?,
        panel_width: reader.u32()?,
        panel_height: reader.u32()?,
    };
    validate_identity(&identity)?;
    Ok(identity)
}

fn push_radio_string(output: &mut Vec<u8>, value: &str) -> Result<(), ProtocolError> {
    if value.len() > MAX_RADIO_NAME {
        return Err(ProtocolError::InvalidValue("radio string"));
    }
    push_string(output, value)
}

fn radio_string(reader: &mut Reader<'_>) -> Result<String, ProtocolError> {
    let value = reader.string()?;
    if value.len() > MAX_RADIO_NAME {
        Err(ProtocolError::InvalidValue("radio string"))
    } else {
        Ok(value)
    }
}

fn wifi_ssid(reader: &mut Reader<'_>) -> Result<String, ProtocolError> {
    let ssid = radio_string(reader)?;
    if ssid.is_empty() || ssid.len() > 32 {
        Err(ProtocolError::InvalidValue("Wi-Fi SSID"))
    } else {
        Ok(ssid)
    }
}

fn read_boolean(reader: &mut Reader<'_>, field: &'static str) -> Result<bool, ProtocolError> {
    match reader.u8()? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(ProtocolError::InvalidValue(field)),
    }
}

fn radio_flags(first: bool, second: bool) -> u8 {
    u8::from(first) | (u8::from(second) << 1)
}

const fn flags_first(flags: u8) -> bool {
    flags & 1 != 0
}

const fn flags_second(flags: u8) -> bool {
    flags & 2 != 0
}

fn valid_radio_flags(flags: u8, field: &'static str) -> Result<u8, ProtocolError> {
    if flags & !3 == 0 {
        Ok(flags)
    } else {
        Err(ProtocolError::InvalidValue(field))
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "one explicit bounded request tag table"
)]
fn decode_device_request(
    reader: &mut Reader<'_>,
    version: u8,
) -> Result<DeviceRequest, ProtocolError> {
    let tag = reader.u8()?;
    match tag {
        1 => fixed_argument(reader, 0).map(|()| DeviceRequest::ReadBattery),
        29 => Ok(DeviceRequest::ReadBatteryDetail),
        30 => Ok(DeviceRequest::ReadCover),
        2 => Ok(DeviceRequest::HoldWifi {
            seconds: reader.u32()?,
        }),
        3 => fixed_argument(reader, 0).map(|()| DeviceRequest::ReleaseWifi),
        4 => Ok(DeviceRequest::KeepAwake {
            seconds: reader.u32()?,
        }),
        5 => fixed_argument(reader, 0).map(|()| DeviceRequest::AllowSleep),
        6 => Ok(DeviceRequest::ScheduleWake {
            seconds: reader.u32()?,
        }),
        7 => fixed_argument(reader, 0).map(|()| DeviceRequest::CancelWake),
        8 => {
            let argument = reader.u32()?;
            let percent = u8::try_from(argument)
                .ok()
                .filter(|percent| *percent <= 100)
                .ok_or(ProtocolError::InvalidValue("frontlight percent"))?;
            Ok(DeviceRequest::SetFrontlight { percent })
        }
        9 => fixed_argument(reader, 0).map(|()| DeviceRequest::ReadFrontlight),
        10 => Ok(DeviceRequest::ReadBluetooth),
        11 => Ok(DeviceRequest::SetBluetooth {
            enabled: read_boolean(reader, "Bluetooth enabled")?,
        }),
        12 => Ok(DeviceRequest::ScanBluetooth),
        13 => Ok(DeviceRequest::PairBluetooth {
            address: radio_string(reader)?,
        }),
        14 => Ok(DeviceRequest::ConnectBluetooth {
            address: radio_string(reader)?,
        }),
        15 => Ok(DeviceRequest::DisconnectBluetooth {
            address: radio_string(reader)?,
        }),
        16 => Ok(DeviceRequest::ForgetBluetooth {
            address: radio_string(reader)?,
        }),
        17 => Ok(DeviceRequest::ReadWifi),
        18 => Ok(DeviceRequest::SetWifi {
            enabled: read_boolean(reader, "Wi-Fi enabled")?,
        }),
        19 => Ok(DeviceRequest::ScanWifi),
        20 => {
            let ssid = wifi_ssid(reader)?;
            let password = radio_string(reader)?;
            if !(password.is_empty() || (8..=63).contains(&password.len())) {
                return Err(ProtocolError::InvalidValue("Wi-Fi credentials"));
            }
            Ok(DeviceRequest::JoinWifi { ssid, password })
        }
        21 => Ok(DeviceRequest::DisconnectWifi),
        22 => Ok(DeviceRequest::ReadAudio),
        23 => match reader.u8()? {
            1 => {
                let name = reader.string()?;
                if is_valid_key(&name) {
                    Ok(DeviceRequest::LoadAudio {
                        source: AudioSource::Shelf(name),
                    })
                } else {
                    Err(ProtocolError::InvalidValue("audio source"))
                }
            }
            2 => {
                let url = reader.string()?;
                if url.starts_with("https://") && url.len() <= MAX_URL_LEN {
                    Ok(DeviceRequest::LoadAudio {
                        source: AudioSource::Stream(url),
                    })
                } else {
                    Err(ProtocolError::InvalidValue("audio source"))
                }
            }
            _ => Err(ProtocolError::InvalidValue("audio source")),
        },
        24 => Ok(DeviceRequest::PlayAudio),
        25 => Ok(DeviceRequest::PauseAudio),
        26 => Ok(DeviceRequest::SeekAudio {
            position_ms: reader.u32()?,
        }),
        27 => Ok(DeviceRequest::StopAudio),
        28 => {
            let percent = reader.u8()?;
            if percent <= 100 {
                Ok(DeviceRequest::SetAudioVolume { percent })
            } else {
                Err(ProtocolError::InvalidValue("audio volume"))
            }
        }
        31 => decode_update(reader),
        32 => Ok(DeviceRequest::ListInstalledApps),
        33 => Ok(DeviceRequest::ReadAppCatalog),
        34 => Ok(DeviceRequest::RefreshAppCatalog),
        35 => decode_app_request(reader, true),
        36 => decode_app_request(reader, false),
        37 => {
            let word = reader.string()?;
            let language = reader.optional_string()?;
            validate_lookup(&word, language.as_deref())?;
            Ok(DeviceRequest::LookupWord { word, language })
        }
        67 if version >= APP_PROGRESS_VERSION => Ok(DeviceRequest::ReadAppInstall),
        68 if version >= APP_PROGRESS_VERSION => Ok(DeviceRequest::StopAppInstall),
        38 => Ok(DeviceRequest::ReadAppLink),
        39 => Ok(DeviceRequest::BeginAppLink),
        40 => Ok(DeviceRequest::PollAppLink),
        41 => Ok(DeviceRequest::DisconnectAppLink),
        42 => Ok(DeviceRequest::ReadIdentity),
        43 => Ok(DeviceRequest::ReadAutoUpdate),
        44 => {
            let flags = valid_radio_flags(reader.u8()?, "auto-update flags")?;
            Ok(DeviceRequest::SetAutoUpdate {
                cobalt: flags_first(flags),
                apps: flags_second(flags),
            })
        }
        45 => Ok(DeviceRequest::ReadUpdateChannel),
        46 => Ok(DeviceRequest::SetUpdateChannel {
            channel: UpdateChannel::from_wire(reader.u8()?)?,
        }),
        47 if version >= FOLIO_VERSION => {
            let name = reader.string()?;
            let value = reader.string()?;
            if !valid_app_id(&name)
                || value.is_empty()
                || value.len() > MAX_APP_SECRET_BYTES
                || value.chars().any(char::is_control)
            {
                return Err(ProtocolError::InvalidValue("application secret"));
            }
            Ok(DeviceRequest::SetSecret {
                name,
                value: SecretValue::new(value),
            })
        }
        50 if version >= SERVER_ACCOUNT_VERSION => {
            let name = reader.string()?;
            let server = reader.string()?;
            let value = reader.string()?;
            if !valid_app_id(&name)
                || !valid_secret_server(&server)
                || value.is_empty()
                || value.len() > MAX_APP_SECRET_BYTES
                || value.chars().any(char::is_control)
            {
                return Err(ProtocolError::InvalidValue("server account"));
            }
            Ok(DeviceRequest::SetServerSecret {
                name,
                server,
                value: SecretValue::new(value),
            })
        }
        51 => {
            let count = usize::from(reader.u8()?);
            if count == 0 || count > MAX_CHECKED_SECRETS {
                return Err(ProtocolError::InvalidValue("secret names"));
            }
            let mut names = Vec::with_capacity(count);
            for _ in 0..count {
                let name = reader.string()?;
                if !valid_app_id(&name) {
                    return Err(ProtocolError::InvalidValue("secret names"));
                }
                names.push(name);
            }
            Ok(DeviceRequest::CheckSecrets { names })
        }
        48 => Ok(DeviceRequest::ListLibrary),
        49 => {
            let id = reader.string()?;
            if !valid_library_id(&id) {
                return Err(ProtocolError::InvalidValue("library id"));
            }
            Ok(DeviceRequest::ReadLibrary { id })
        }
        52 if version >= TEXT_ENTRY_VERSION => decode_text_request(reader),
        53 if version >= AUDIOBOOK_VERSION => Ok(DeviceRequest::ListAudio),
        54 if version >= AUDIOBOOK_VERSION => {
            let id = reader.string()?;
            if !valid_library_id(&id) {
                return Err(ProtocolError::InvalidValue("audio source"));
            }
            Ok(DeviceRequest::LoadAudio {
                source: AudioSource::Library(id),
            })
        }
        55 if version >= AUDIOBOOK_VERSION => Ok(DeviceRequest::ReadAudioDetail),
        56 if version >= AUDIOBOOK_VERSION => Ok(DeviceRequest::SetAudioSpeed {
            percent: reader.u16()?,
        }),
        57 if version >= NOTICES_VERSION => Ok(DeviceRequest::MarkNoticesRead),
        58 if version >= NOTICES_VERSION => Ok(DeviceRequest::ClearNotices),
        59 if version >= NOTICES_VERSION => Ok(DeviceRequest::OpenNotice { id: reader.u64()? }),
        60 if version >= ARTICLES_VERSION => {
            let id = reader.string()?;
            if !valid_library_id(&id) {
                return Err(ProtocolError::InvalidValue("library id"));
            }
            Ok(DeviceRequest::RemoveDocument { id })
        }
        61 if version >= TIME_ZONE_VERSION => Ok(DeviceRequest::ReadTimeZone),
        62 if version >= TIME_ZONE_VERSION => {
            let zone = reader.string()?;
            if !zone.is_empty() && !valid_time_zone(&zone) {
                return Err(ProtocolError::InvalidValue("time zone"));
            }
            Ok(DeviceRequest::SetTimeZone { zone })
        }
        63 if version >= LIBRARY_RANGE_VERSION => {
            let id = reader.string()?;
            if !valid_library_id(&id) {
                return Err(ProtocolError::InvalidValue("library id"));
            }
            let offset = reader.u32()?;
            let length = reader.u32()?;
            if !valid_library_range_length(length) {
                return Err(ProtocolError::InvalidValue("library range"));
            }
            Ok(DeviceRequest::ReadLibraryRange { id, offset, length })
        }
        64 if version >= WARMTH_VERSION => Ok(DeviceRequest::ReadWarmth),
        65 if version >= WARMTH_VERSION => {
            let percent = reader.u8()?;
            if percent > 100 {
                return Err(ProtocolError::InvalidValue("warmth percent"));
            }
            Ok(DeviceRequest::SetWarmth { percent })
        }
        66 if version >= RETURN_TO_READER_VERSION => Ok(DeviceRequest::ReturnToReader),
        _ => Err(ProtocolError::InvalidValue("device request")),
    }
}

fn decode_text_request(reader: &mut Reader<'_>) -> Result<DeviceRequest, ProtocolError> {
    let prompt = reader.string()?;
    let hint = reader.string()?;
    let initial = reader.string()?;
    let submit = reader.string()?;
    let kind = decode_field_kind(reader.u8()?)?;
    let save_as = match reader.u8()? {
        0 => None,
        1 => Some(SecretTarget {
            name: reader.string()?,
            server: reader.optional_string()?,
            username: reader.optional_string()?,
        }),
        _ => return Err(ProtocolError::InvalidValue("text field")),
    };
    if !valid_text_request(&prompt, &hint, &initial, &submit, kind, save_as.as_ref()) {
        return Err(ProtocolError::InvalidValue("text field"));
    }
    Ok(DeviceRequest::TypeText {
        prompt,
        hint,
        initial,
        submit,
        kind,
        save_as,
    })
}

fn decode_text_outcome(reader: &mut Reader<'_>) -> Result<TextOutcome, ProtocolError> {
    Ok(match reader.u8()? {
        1 => {
            let text = reader.string()?;
            if !valid_typed(&text) {
                return Err(ProtocolError::InvalidValue("typed text"));
            }
            TextOutcome::Typed(text)
        }
        2 => TextOutcome::Saved,
        3 => TextOutcome::Cancelled,
        4 => TextOutcome::Denied(DenyReason::try_from(reader.u8()?)?),
        5 => TextOutcome::Failed(DeviceError::try_from(reader.u8()?)?),
        _ => return Err(ProtocolError::InvalidValue("text outcome")),
    })
}

/// Both fields are checked here as well as at the encoder, so a peer that
/// skipped the encoder cannot hand the runtime an unverifiable job.
fn decode_update(reader: &mut Reader<'_>) -> Result<DeviceRequest, ProtocolError> {
    let url = reader.string()?;
    if !url.starts_with("https://") || url.len() > MAX_URL_LEN {
        return Err(ProtocolError::InvalidValue("update url"));
    }
    let sha256 = reader.string()?;
    if !is_hex_digest(&sha256) {
        return Err(ProtocolError::InvalidValue("update digest"));
    }
    Ok(DeviceRequest::Update { url, sha256 })
}

fn decode_app_request(
    reader: &mut Reader<'_>,
    install: bool,
) -> Result<DeviceRequest, ProtocolError> {
    let id = reader.string()?;
    if !valid_app_id(&id) {
        return Err(ProtocolError::InvalidValue("application id"));
    }
    Ok(if install {
        DeviceRequest::InstallApp { id }
    } else {
        DeviceRequest::UninstallApp { id }
    })
}

fn fixed_argument(reader: &mut Reader<'_>, expected: u32) -> Result<(), ProtocolError> {
    if reader.u32()? == expected {
        Ok(())
    } else {
        Err(ProtocolError::InvalidValue("device request argument"))
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "one explicit bounded result tag table"
)]
fn encode_device_result(
    output: &mut Vec<u8>,
    result: &DeviceResult,
    version: u8,
) -> Result<(), ProtocolError> {
    match result {
        DeviceResult::Done => output.push(1),
        DeviceResult::Granted { seconds } => {
            output.push(2);
            push_u32(output, *seconds);
        }
        DeviceResult::Battery { percent, charging } => {
            output.push(3);
            output.push(*percent);
            output.push(u8::from(*charging));
        }
        DeviceResult::BatteryDetail(detail) => {
            output.push(10);
            push_battery_detail(output, detail)?;
        }
        DeviceResult::Cover {
            available,
            magnet_present,
        } => output.extend_from_slice(&[11, u8::from(*available), u8::from(*magnet_present)]),
        DeviceResult::Frontlight { percent } => {
            output.push(4);
            output.push(*percent);
        }
        DeviceResult::Warmth { .. } if version < WARMTH_VERSION => {
            return Err(ProtocolError::UnsupportedVersion(version));
        }
        DeviceResult::Warmth { percent, steps } => {
            if !valid_warmth(*percent, *steps) {
                return Err(ProtocolError::InvalidValue("warmth"));
            }
            output.extend_from_slice(&[27, *percent, *steps]);
        }
        DeviceResult::Denied(reason) => {
            output.push(5);
            output.push(*reason as u8);
        }
        DeviceResult::Bluetooth {
            available,
            enabled,
            devices,
            restart_on_exit,
        } => {
            if devices.len() > MAX_RADIO_DEVICES {
                return Err(ProtocolError::InvalidValue("too many Bluetooth devices"));
            }
            output.extend_from_slice(&[6, radio_flags(*available, *enabled)]);
            output.push(u8::try_from(devices.len()).map_err(|_| ProtocolError::FrameTooLarge)?);
            for device in devices {
                push_radio_string(output, &device.address)?;
                push_radio_string(output, &device.name)?;
                output.push(device.kind as u8);
                output.push(radio_flags(device.paired, device.connected));
            }
            // Trailing, so the shape the device list already had is untouched
            // and only the tail is new.
            output.push(u8::from(*restart_on_exit));
        }
        DeviceResult::Wifi {
            available,
            enabled,
            connected_ssid,
            networks,
        } => {
            if networks.len() > MAX_RADIO_DEVICES {
                return Err(ProtocolError::InvalidValue("too many Wi-Fi networks"));
            }
            output.extend_from_slice(&[7, radio_flags(*available, *enabled)]);
            match connected_ssid {
                Some(ssid) => {
                    if ssid.is_empty() || ssid.len() > 32 {
                        return Err(ProtocolError::InvalidValue("Wi-Fi SSID"));
                    }
                    output.push(1);
                    push_radio_string(output, ssid)?;
                }
                None => output.push(0),
            }
            output.push(u8::try_from(networks.len()).map_err(|_| ProtocolError::FrameTooLarge)?);
            for network in networks {
                if network.ssid.is_empty() || network.ssid.len() > 32 {
                    return Err(ProtocolError::InvalidValue("Wi-Fi SSID"));
                }
                push_radio_string(output, &network.ssid)?;
                push_u16(output, u16::from_be_bytes(network.signal_dbm.to_be_bytes()));
                output.push(radio_flags(network.secured, network.connected));
            }
        }
        DeviceResult::Failed(error) => {
            output.extend_from_slice(&[8, *error as u8]);
        }
        DeviceResult::Audio {
            available,
            state,
            position_ms,
            duration_ms,
            volume,
        } => {
            if *volume > 100 {
                return Err(ProtocolError::InvalidValue("audio volume"));
            }
            output.extend_from_slice(&[9, u8::from(*available), *state as u8]);
            push_u32(output, *position_ms);
            push_u32(output, *duration_ms);
            output.push(*volume);
        }
        DeviceResult::Apps { entries } => {
            if entries.len() > MAX_APP_CATALOG_ENTRIES {
                return Err(ProtocolError::InvalidValue("too many applications"));
            }
            output.push(12);
            push_u16(
                output,
                u16::try_from(entries.len()).map_err(|_| ProtocolError::FrameTooLarge)?,
            );
            for entry in entries {
                encode_app_info(output, entry, version)?;
            }
        }
        DeviceResult::Dictionary { word, entries } => {
            validate_lookup(word, None)?;
            if entries.len() > MAX_DICTIONARY_ENTRIES {
                return Err(ProtocolError::InvalidValue("too many dictionary entries"));
            }
            output.push(13);
            push_string(output, word)?;
            output.push(u8::try_from(entries.len()).map_err(|_| ProtocolError::FrameTooLarge)?);
            for entry in entries {
                validate_dictionary_entry(entry)?;
                push_string(output, &entry.dictionary)?;
                push_string(output, &entry.language)?;
                push_string(output, &entry.headword)?;
                push_string(output, &entry.definition)?;
            }
        }
        DeviceResult::AppLink(state) => {
            output.push(14);
            encode_app_link(output, state)?;
        }
        DeviceResult::RemoteInstall(outcome) => {
            output.push(15);
            encode_remote_install(output, outcome)?;
        }
        DeviceResult::Identity(identity) => {
            output.push(16);
            push_identity(output, identity)?;
        }
        DeviceResult::AutoUpdate { cobalt, apps } => {
            output.extend_from_slice(&[17, radio_flags(*cobalt, *apps)]);
        }
        DeviceResult::UpdateChannel(channel) => output.extend_from_slice(&[18, channel.wire()]),
        DeviceResult::TimeZone {
            zone,
            offset_minutes,
        } => {
            let zone = zone.as_deref().unwrap_or_default();
            if (!zone.is_empty() && !valid_time_zone(zone))
                || !(-900..=900).contains(offset_minutes)
            {
                return Err(ProtocolError::InvalidValue("time zone"));
            }
            output.push(25);
            push_string(output, zone)?;
            output.extend_from_slice(&offset_minutes.to_be_bytes());
        }
        DeviceResult::Library { entries, truncated } => {
            if entries.len() > MAX_LIBRARY_ENTRIES {
                return Err(ProtocolError::InvalidValue("library listing"));
            }
            output.push(19);
            push_u16(
                output,
                u16::try_from(entries.len()).map_err(|_| ProtocolError::FrameTooLarge)?,
            );
            output.push(u8::from(*truncated));
            for entry in entries {
                encode_library_entry(output, entry)?;
            }
        }
        DeviceResult::LibraryDocument { id, bytes } => {
            if !valid_library_id(id) || bytes.len() > MAX_LIBRARY_DOCUMENT_BYTES {
                return Err(ProtocolError::InvalidValue("library document"));
            }
            output.push(20);
            push_string(output, id)?;
            push_u32(
                output,
                u32::try_from(bytes.len()).map_err(|_| ProtocolError::FrameTooLarge)?,
            );
            output.extend_from_slice(bytes);
        }
        DeviceResult::LibraryRange { .. } if version < LIBRARY_RANGE_VERSION => {
            return Err(ProtocolError::UnsupportedVersion(version));
        }
        DeviceResult::LibraryRange {
            id,
            offset,
            size,
            stamp,
            bytes,
        } => {
            if !valid_library_id(id) || !valid_library_range(*offset, *size, bytes.len()) {
                return Err(ProtocolError::InvalidValue("library range"));
            }
            output.push(26);
            push_string(output, id)?;
            push_u32(output, *offset);
            push_u32(output, *size);
            push_u64(output, *stamp);
            push_u32(
                output,
                u32::try_from(bytes.len()).map_err(|_| ProtocolError::FrameTooLarge)?,
            );
            output.extend_from_slice(bytes);
        }
        DeviceResult::AudioLibrary { entries, truncated } => {
            if entries.len() > MAX_AUDIO_ENTRIES || !entries.iter().all(valid_audio_entry) {
                return Err(ProtocolError::InvalidValue("audio listing"));
            }
            output.push(23);
            push_u16(
                output,
                u16::try_from(entries.len()).map_err(|_| ProtocolError::FrameTooLarge)?,
            );
            output.push(u8::from(*truncated));
            for entry in entries {
                push_string(output, &entry.id)?;
                push_string(output, &entry.title)?;
                output.push(entry.kind);
                push_u16(output, entry.parts);
                push_u64(output, entry.bytes);
            }
        }
        DeviceResult::AudioDetail(detail) => {
            if !detail.is_valid() {
                return Err(ProtocolError::InvalidValue("audio detail"));
            }
            output.push(24);
            for text in [
                &detail.title,
                &detail.author,
                &detail.narrator,
                &detail.album,
                &detail.format,
            ] {
                push_string(output, text)?;
            }
            push_u32(output, detail.duration_ms);
            push_u16(
                output,
                u16::try_from(detail.chapters.len()).map_err(|_| ProtocolError::FrameTooLarge)?,
            );
            for chapter in &detail.chapters {
                push_u32(output, chapter.start_ms);
                push_string(output, &chapter.title)?;
            }
            push_u32(
                output,
                u32::try_from(detail.cover.len()).map_err(|_| ProtocolError::FrameTooLarge)?,
            );
            output.extend_from_slice(&detail.cover);
        }
        DeviceResult::Secrets { present } if valid_secret_names(present) => {
            output.push(21);
            output.push(u8::try_from(present.len()).map_err(|_| ProtocolError::FrameTooLarge)?);
            for name in present {
                push_string(output, name)?;
            }
        }
        DeviceResult::Secrets { .. } => {
            return Err(ProtocolError::InvalidValue("secret names"));
        }
        DeviceResult::AppInstall { .. } if version < APP_PROGRESS_VERSION => {
            return Err(ProtocolError::UnsupportedVersion(version));
        }
        DeviceResult::AppInstall { done, total } if done <= total => {
            output.push(28);
            output.extend_from_slice(&done.to_be_bytes());
            output.extend_from_slice(&total.to_be_bytes());
        }
        DeviceResult::AppInstall { .. } => {
            return Err(ProtocolError::InvalidValue("application download"));
        }
        DeviceResult::Text(_) if version < TEXT_ENTRY_VERSION => {
            return Err(ProtocolError::UnsupportedVersion(version));
        }
        DeviceResult::Text(outcome) => {
            output.push(22);
            match outcome {
                TextOutcome::Typed(text) if valid_typed(text) => {
                    output.push(1);
                    push_string(output, text)?;
                }
                TextOutcome::Typed(_) => return Err(ProtocolError::InvalidValue("typed text")),
                TextOutcome::Saved => output.push(2),
                TextOutcome::Cancelled => output.push(3),
                TextOutcome::Denied(reason) => output.extend_from_slice(&[4, *reason as u8]),
                TextOutcome::Failed(error) => output.extend_from_slice(&[5, *error as u8]),
            }
        }
    }
    Ok(())
}

fn valid_app_link_code(code: &str) -> bool {
    code.len() == 8
        && code
            .bytes()
            .all(|byte| b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ".contains(&byte))
}

fn encode_app_link(output: &mut Vec<u8>, state: &AppLinkState) -> Result<(), ProtocolError> {
    match state {
        AppLinkState::Unpaired => output.push(1),
        AppLinkState::Pairing {
            code,
            url,
            expires_in,
        } => {
            if !valid_app_link_code(code)
                || !url.starts_with("https://")
                || url.len() > MAX_URL_LEN
                || *expires_in > MAX_APP_LINK_EXPIRES_IN
            {
                return Err(ProtocolError::InvalidValue("application link"));
            }
            output.push(2);
            push_string(output, code)?;
            push_string(output, url)?;
            push_u32(output, *expires_in);
        }
        AppLinkState::Paired { browsers } if *browsers <= MAX_APP_LINK_BROWSERS => {
            output.extend_from_slice(&[3, *browsers]);
        }
        AppLinkState::Paired { .. } => {
            return Err(ProtocolError::InvalidValue("application link"));
        }
    }
    Ok(())
}

fn encode_remote_install(
    output: &mut Vec<u8>,
    outcome: &RemoteInstallOutcome,
) -> Result<(), ProtocolError> {
    let (tag, id, minimum_cobalt_version) = match outcome {
        RemoteInstallOutcome::None => {
            output.push(1);
            return Ok(());
        }
        RemoteInstallOutcome::Installed { id } => (2, id, None),
        RemoteInstallOutcome::Updated { id } => (3, id, None),
        RemoteInstallOutcome::AlreadyInstalled { id } => (4, id, None),
        RemoteInstallOutcome::Included { id } => (5, id, None),
        RemoteInstallOutcome::Unavailable { id } => (6, id, None),
        RemoteInstallOutcome::RequiresCobalt {
            id,
            minimum_cobalt_version,
        } => (7, id, Some(minimum_cobalt_version)),
    };
    if !valid_app_id(id) {
        return Err(ProtocolError::InvalidValue("application id"));
    }
    if minimum_cobalt_version.is_some_and(|version| !valid_cobalt_version(version)) {
        return Err(ProtocolError::InvalidValue("Cobalt version"));
    }
    output.push(tag);
    push_string(output, id)?;
    if let Some(version) = minimum_cobalt_version {
        push_string(output, version)?;
    }
    Ok(())
}

fn encode_app_info(
    output: &mut Vec<u8>,
    entry: &AppInfo,
    protocol: u8,
) -> Result<(), ProtocolError> {
    validate_app_info(entry)?;
    for text in [
        &entry.id,
        &entry.title,
        &entry.label,
        &entry.summary,
        &entry.version,
        &entry.minimum_cobalt_version,
    ] {
        push_string(output, text)?;
    }
    output.push(glyph_tag(entry.glyph, protocol));
    output.push(u8::try_from(entry.capabilities.len()).map_err(|_| ProtocolError::FrameTooLarge)?);
    for capability in &entry.capabilities {
        push_string(output, capability)?;
    }
    match &entry.installed_version {
        Some(version) => {
            output.push(1);
            push_string(output, version)?;
        }
        None => output.push(0),
    }
    Ok(())
}

fn validate_app_info(entry: &AppInfo) -> Result<(), ProtocolError> {
    if !valid_app_id(&entry.id)
        || entry.title.is_empty()
        || entry.title.len() > 96
        || entry.label.is_empty()
        || entry.label.len() > 32
        || entry.summary.is_empty()
        || entry.summary.len() > 512
        || !valid_version(&entry.version)
        || !valid_cobalt_version(&entry.minimum_cobalt_version)
        || entry
            .installed_version
            .as_deref()
            .is_some_and(|version| !valid_version(version))
        || entry.capabilities.len() > MAX_APP_CAPABILITIES
        || entry
            .capabilities
            .iter()
            .any(|capability| capability.is_empty() || capability.len() > 32)
    {
        return Err(ProtocolError::InvalidValue("application metadata"));
    }
    Ok(())
}

fn valid_version(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= MAX_APP_VERSION_LEN
        && version
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'+'))
}

fn valid_cobalt_version(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= MAX_APP_VERSION_LEN
        && version
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

fn decode_device_result(
    reader: &mut Reader<'_>,
    version: u8,
) -> Result<DeviceResult, ProtocolError> {
    match reader.u8()? {
        22 if version >= TEXT_ENTRY_VERSION => decode_text_outcome(reader).map(DeviceResult::Text),
        1 => Ok(DeviceResult::Done),
        2 => Ok(DeviceResult::Granted {
            seconds: reader.u32()?,
        }),
        3 => decode_battery_result(reader),
        10 => battery_detail(reader).map(DeviceResult::BatteryDetail),
        11 => Ok(DeviceResult::Cover {
            available: read_boolean(reader, "cover sensor available")?,
            magnet_present: read_boolean(reader, "cover magnet present")?,
        }),
        4 => {
            let percent = reader.u8()?;
            if percent > 100 {
                return Err(ProtocolError::InvalidValue("frontlight percent"));
            }
            Ok(DeviceResult::Frontlight { percent })
        }
        5 => Ok(DeviceResult::Denied(DenyReason::try_from(reader.u8()?)?)),
        6 => decode_bluetooth_result(reader),
        7 => {
            let flags = valid_radio_flags(reader.u8()?, "Wi-Fi state flags")?;
            let connected_ssid = match reader.u8()? {
                0 => None,
                1 => Some(wifi_ssid(reader)?),
                _ => return Err(ProtocolError::InvalidValue("Wi-Fi connection flag")),
            };
            let count = usize::from(reader.u8()?);
            if count > MAX_RADIO_DEVICES {
                return Err(ProtocolError::InvalidValue("too many Wi-Fi networks"));
            }
            let mut networks = Vec::with_capacity(count);
            for _ in 0..count {
                let ssid = wifi_ssid(reader)?;
                let signal_dbm = i16::from_be_bytes(reader.u16()?.to_be_bytes());
                let network_flags = valid_radio_flags(reader.u8()?, "Wi-Fi network flags")?;
                networks.push(WifiNetwork {
                    ssid,
                    signal_dbm,
                    secured: flags_first(network_flags),
                    connected: flags_second(network_flags),
                });
            }
            Ok(DeviceResult::Wifi {
                available: flags_first(flags),
                enabled: flags_second(flags),
                connected_ssid,
                networks,
            })
        }
        8 => Ok(DeviceResult::Failed(DeviceError::try_from(reader.u8()?)?)),
        9 => decode_audio_result(reader),
        12 => decode_apps_result(reader, version),
        13 => decode_dictionary_result(reader),
        14 => decode_app_link(reader),
        15 => decode_remote_install(reader),
        16 => identity(reader).map(DeviceResult::Identity),
        17 => decode_auto_update(reader),
        18 => UpdateChannel::from_wire(reader.u8()?).map(DeviceResult::UpdateChannel),
        21 => {
            let count = usize::from(reader.u8()?);
            if count > MAX_CHECKED_SECRETS {
                return Err(ProtocolError::InvalidValue("secret names"));
            }
            let mut present = Vec::with_capacity(count);
            for _ in 0..count {
                let name = reader.string()?;
                if !valid_app_id(&name) {
                    return Err(ProtocolError::InvalidValue("secret names"));
                }
                present.push(name);
            }
            Ok(DeviceResult::Secrets { present })
        }
        19 => decode_library_result(reader),
        20 => decode_library_document(reader),
        23 if version >= AUDIOBOOK_VERSION => decode_audio_library(reader),
        24 if version >= AUDIOBOOK_VERSION => decode_audio_detail(reader),
        25 if version >= TIME_ZONE_VERSION => {
            let zone = reader.string()?;
            let offset_minutes = i16::from_be_bytes(reader.u16()?.to_be_bytes());
            if (!zone.is_empty() && !valid_time_zone(&zone))
                || !(-900..=900).contains(&offset_minutes)
            {
                return Err(ProtocolError::InvalidValue("time zone"));
            }
            Ok(DeviceResult::TimeZone {
                zone: (!zone.is_empty()).then_some(zone),
                offset_minutes,
            })
        }
        26 if version >= LIBRARY_RANGE_VERSION => decode_library_range(reader),
        27 if version >= WARMTH_VERSION => decode_warmth(reader),
        28 if version >= APP_PROGRESS_VERSION => decode_app_install(reader),
        _ => Err(ProtocolError::InvalidValue("device result")),
    }
}

fn decode_app_install(reader: &mut Reader<'_>) -> Result<DeviceResult, ProtocolError> {
    let (done, total) = (reader.u32()?, reader.u32()?);
    if done > total {
        return Err(ProtocolError::InvalidValue("application download"));
    }
    Ok(DeviceResult::AppInstall { done, total })
}

fn decode_warmth(reader: &mut Reader<'_>) -> Result<DeviceResult, ProtocolError> {
    let percent = reader.u8()?;
    let steps = reader.u8()?;
    if !valid_warmth(percent, steps) {
        return Err(ProtocolError::InvalidValue("warmth"));
    }
    Ok(DeviceResult::Warmth { percent, steps })
}

/// A warmth reading both ends of the wire can act on: a percentage, and a
/// count of settings a percentage can address.
const fn valid_warmth(percent: u8, steps: u8) -> bool {
    percent <= 100 && steps >= MIN_WARMTH_STEPS && steps <= MAX_WARMTH_STEPS
}

/// A standard zone name: `Region/City`, in the letters, digits and few marks
/// such names use. Whether the runtime knows it is the runtime's question.
fn valid_time_zone(zone: &str) -> bool {
    zone.len() <= MAX_TIME_ZONE_LEN
        && zone.contains('/')
        && !zone.starts_with('/')
        && !zone.ends_with('/')
        && !zone.contains("//")
        && zone
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'_' | b'-' | b'+'))
}

fn valid_library_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_LIBRARY_ID_LEN
        && !id.starts_with('/')
        && !id.chars().any(char::is_control)
        && !id.split('/').any(|part| part == "..")
}

/// The kinds a shelf entry may name: EPUB, Markdown, HTML, text, PDF, Kepub.
///
/// Kept beside both halves of the entry codec because the two ends disagreeing
/// about it is not a dropped tile. The listing is encoded as one value, so an
/// entry the encoder refuses fails the whole reply, and a reply that cannot be
/// written ends the session that was hosting the shelf.
const LIBRARY_KINDS: std::ops::RangeInclusive<u8> = 1..=6;

fn encode_library_entry(output: &mut Vec<u8>, entry: &LibraryEntry) -> Result<(), ProtocolError> {
    if !valid_library_id(&entry.id)
        || entry.title.is_empty()
        || entry.title.len() > MAX_LIBRARY_TITLE_LEN
        || !LIBRARY_KINDS.contains(&entry.kind)
    {
        return Err(ProtocolError::InvalidValue("library entry"));
    }
    push_string(output, &entry.id)?;
    push_string(output, &entry.title)?;
    output.push(entry.kind);
    push_u32(output, entry.bytes);
    output.push(u8::from(entry.on_card));
    Ok(())
}

fn decode_library_entry(reader: &mut Reader<'_>) -> Result<LibraryEntry, ProtocolError> {
    let id = reader.string()?;
    let title = reader.string()?;
    let kind = reader.u8()?;
    let bytes = reader.u32()?;
    let on_card = read_boolean(reader, "library on card")?;
    if !valid_library_id(&id)
        || title.is_empty()
        || title.len() > MAX_LIBRARY_TITLE_LEN
        || !LIBRARY_KINDS.contains(&kind)
    {
        return Err(ProtocolError::InvalidValue("library entry"));
    }
    Ok(LibraryEntry {
        id,
        title,
        kind,
        bytes,
        on_card,
    })
}

fn decode_library_result(reader: &mut Reader<'_>) -> Result<DeviceResult, ProtocolError> {
    let count = usize::from(reader.u16()?);
    if count > MAX_LIBRARY_ENTRIES {
        return Err(ProtocolError::InvalidValue("library listing"));
    }
    let truncated = read_boolean(reader, "library truncated")?;
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        entries.push(decode_library_entry(reader)?);
    }
    Ok(DeviceResult::Library { entries, truncated })
}

fn decode_audio_library(reader: &mut Reader<'_>) -> Result<DeviceResult, ProtocolError> {
    let count = usize::from(reader.u16()?);
    if count > MAX_AUDIO_ENTRIES {
        return Err(ProtocolError::InvalidValue("audio listing"));
    }
    let truncated = read_boolean(reader, "audio listing truncated")?;
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let entry = AudioEntry {
            id: reader.string()?,
            title: reader.string()?,
            kind: reader.u8()?,
            parts: reader.u16()?,
            bytes: reader.u64()?,
        };
        if !valid_audio_entry(&entry) {
            return Err(ProtocolError::InvalidValue("audio entry"));
        }
        entries.push(entry);
    }
    Ok(DeviceResult::AudioLibrary { entries, truncated })
}

fn decode_audio_detail(reader: &mut Reader<'_>) -> Result<DeviceResult, ProtocolError> {
    let title = reader.string()?;
    let author = reader.string()?;
    let narrator = reader.string()?;
    let album = reader.string()?;
    let format = reader.string()?;
    let duration_ms = reader.u32()?;
    let count = usize::from(reader.u16()?);
    if count > MAX_AUDIO_CHAPTERS {
        return Err(ProtocolError::InvalidValue("audio chapters"));
    }
    let mut chapters = Vec::with_capacity(count);
    for _ in 0..count {
        chapters.push(AudioChapter {
            start_ms: reader.u32()?,
            title: reader.string()?,
        });
    }
    let length = usize::try_from(reader.u32()?).unwrap_or(usize::MAX);
    if length > MAX_AUDIO_COVER_BYTES {
        return Err(ProtocolError::InvalidValue("audio cover"));
    }
    let cover = reader.take(length)?.to_vec();
    let detail = AudioDetail {
        title,
        author,
        narrator,
        album,
        format,
        duration_ms,
        chapters,
        cover,
    };
    if !detail.is_valid() {
        return Err(ProtocolError::InvalidValue("audio detail"));
    }
    Ok(DeviceResult::AudioDetail(detail))
}

fn decode_library_document(reader: &mut Reader<'_>) -> Result<DeviceResult, ProtocolError> {
    let id = reader.string()?;
    let length = usize::try_from(reader.u32()?).unwrap_or(usize::MAX);
    if !valid_library_id(&id) || length > MAX_LIBRARY_DOCUMENT_BYTES {
        return Err(ProtocolError::InvalidValue("library document"));
    }
    let bytes = reader.take(length)?.to_vec();
    Ok(DeviceResult::LibraryDocument { id, bytes })
}

/// Whether a range request asks for a piece the wire can carry. A request for
/// nothing is refused as well: it could only be answered with nothing, which
/// is also how the end of the file is answered, and a reader that cannot tell
/// the two apart asks for the same nothing for ever.
fn valid_library_range_length(length: u32) -> bool {
    usize::try_from(length).is_ok_and(|length| (1..=MAX_LIBRARY_RANGE_BYTES).contains(&length))
}

/// Whether a range answer describes bytes that are inside the file it says
/// they came from. Checked at both ends, because a reader copies each piece
/// to `offset` in a buffer it sized from `size`, and an answer that claimed a
/// megabyte of a ten-byte file would be believed.
fn valid_library_range(offset: u32, size: u32, length: usize) -> bool {
    let left = u64::from(size).saturating_sub(u64::from(offset));
    length <= MAX_LIBRARY_RANGE_BYTES && u64::try_from(length).is_ok_and(|length| length <= left)
}

fn decode_library_range(reader: &mut Reader<'_>) -> Result<DeviceResult, ProtocolError> {
    let id = reader.string()?;
    let offset = reader.u32()?;
    let size = reader.u32()?;
    let stamp = reader.u64()?;
    let length = usize::try_from(reader.u32()?).unwrap_or(usize::MAX);
    if !valid_library_id(&id) || !valid_library_range(offset, size, length) {
        return Err(ProtocolError::InvalidValue("library range"));
    }
    let bytes = reader.take(length)?.to_vec();
    Ok(DeviceResult::LibraryRange {
        id,
        offset,
        size,
        stamp,
        bytes,
    })
}

fn decode_auto_update(reader: &mut Reader<'_>) -> Result<DeviceResult, ProtocolError> {
    let flags = valid_radio_flags(reader.u8()?, "auto-update flags")?;
    Ok(DeviceResult::AutoUpdate {
        cobalt: flags_first(flags),
        apps: flags_second(flags),
    })
}

fn decode_battery_result(reader: &mut Reader<'_>) -> Result<DeviceResult, ProtocolError> {
    let percent = reader.u8()?;
    if percent > 100 {
        return Err(ProtocolError::InvalidValue("battery percent"));
    }
    let charging = match reader.u8()? {
        0 => false,
        1 => true,
        _ => return Err(ProtocolError::InvalidValue("charging flag")),
    };
    Ok(DeviceResult::Battery { percent, charging })
}

fn decode_bluetooth_result(reader: &mut Reader<'_>) -> Result<DeviceResult, ProtocolError> {
    let flags = valid_radio_flags(reader.u8()?, "Bluetooth state flags")?;
    let count = usize::from(reader.u8()?);
    if count > MAX_RADIO_DEVICES {
        return Err(ProtocolError::InvalidValue("too many Bluetooth devices"));
    }
    let mut devices = Vec::with_capacity(count);
    for _ in 0..count {
        let address = radio_string(reader)?;
        let name = radio_string(reader)?;
        let kind = BluetoothDeviceKind::try_from(reader.u8()?)?;
        let device_flags = valid_radio_flags(reader.u8()?, "Bluetooth device flags")?;
        devices.push(BluetoothDevice {
            address,
            name,
            kind,
            paired: flags_first(device_flags),
            connected: flags_second(device_flags),
        });
    }
    let restart_on_exit = match reader.u8()? {
        0 => false,
        1 => true,
        _ => return Err(ProtocolError::InvalidValue("Bluetooth restart flag")),
    };
    Ok(DeviceResult::Bluetooth {
        available: flags_first(flags),
        enabled: flags_second(flags),
        devices,
        restart_on_exit,
    })
}

fn decode_app_link(reader: &mut Reader<'_>) -> Result<DeviceResult, ProtocolError> {
    let state = match reader.u8()? {
        1 => AppLinkState::Unpaired,
        2 => {
            let code = reader.string()?;
            let url = reader.string()?;
            let expires_in = reader.u32()?;
            if !valid_app_link_code(&code)
                || !url.starts_with("https://")
                || url.len() > MAX_URL_LEN
                || expires_in > MAX_APP_LINK_EXPIRES_IN
            {
                return Err(ProtocolError::InvalidValue("application link"));
            }
            AppLinkState::Pairing {
                code,
                url,
                expires_in,
            }
        }
        3 => {
            let browsers = reader.u8()?;
            if browsers > MAX_APP_LINK_BROWSERS {
                return Err(ProtocolError::InvalidValue("application link"));
            }
            AppLinkState::Paired { browsers }
        }
        _ => return Err(ProtocolError::InvalidValue("application link")),
    };
    Ok(DeviceResult::AppLink(state))
}

fn decode_remote_install(reader: &mut Reader<'_>) -> Result<DeviceResult, ProtocolError> {
    let tag = reader.u8()?;
    if tag == 1 {
        return Ok(DeviceResult::RemoteInstall(RemoteInstallOutcome::None));
    }
    if !(2..=7).contains(&tag) {
        return Err(ProtocolError::InvalidValue("remote install outcome"));
    }
    let id = reader.string()?;
    if !valid_app_id(&id) {
        return Err(ProtocolError::InvalidValue("application id"));
    }
    let outcome = match tag {
        2 => RemoteInstallOutcome::Installed { id },
        3 => RemoteInstallOutcome::Updated { id },
        4 => RemoteInstallOutcome::AlreadyInstalled { id },
        5 => RemoteInstallOutcome::Included { id },
        6 => RemoteInstallOutcome::Unavailable { id },
        7 => {
            let minimum_cobalt_version = reader.string()?;
            if !valid_cobalt_version(&minimum_cobalt_version) {
                return Err(ProtocolError::InvalidValue("Cobalt version"));
            }
            RemoteInstallOutcome::RequiresCobalt {
                id,
                minimum_cobalt_version,
            }
        }
        _ => unreachable!("tag range checked above"),
    };
    Ok(DeviceResult::RemoteInstall(outcome))
}

fn validate_lookup(word: &str, language: Option<&str>) -> Result<(), ProtocolError> {
    if word.trim().is_empty()
        || word.len() > MAX_LOOKUP_WORD_BYTES
        || language.is_some_and(|language| {
            language.is_empty()
                || language.len() > 16
                || !language
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
    {
        return Err(ProtocolError::InvalidValue("dictionary lookup"));
    }
    Ok(())
}

fn validate_dictionary_entry(entry: &DictionaryEntry) -> Result<(), ProtocolError> {
    if entry.dictionary.is_empty()
        || entry.dictionary.len() > 96
        || entry.language.is_empty()
        || entry.language.len() > 16
        || entry.headword.is_empty()
        || entry.headword.len() > MAX_LOOKUP_WORD_BYTES
        || entry.definition.is_empty()
        || entry.definition.len() > MAX_DICTIONARY_DEFINITION_BYTES
    {
        return Err(ProtocolError::InvalidValue("dictionary entry"));
    }
    Ok(())
}

fn decode_dictionary_result(reader: &mut Reader<'_>) -> Result<DeviceResult, ProtocolError> {
    let word = reader.string()?;
    validate_lookup(&word, None)?;
    let count = usize::from(reader.u8()?);
    if count > MAX_DICTIONARY_ENTRIES {
        return Err(ProtocolError::InvalidValue("too many dictionary entries"));
    }
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let entry = DictionaryEntry {
            dictionary: reader.string()?,
            language: reader.string()?,
            headword: reader.string()?,
            definition: reader.string()?,
        };
        validate_dictionary_entry(&entry)?;
        entries.push(entry);
    }
    Ok(DeviceResult::Dictionary { word, entries })
}

fn decode_apps_result(
    reader: &mut Reader<'_>,
    protocol: u8,
) -> Result<DeviceResult, ProtocolError> {
    let count = usize::from(reader.u16()?);
    if count > MAX_APP_CATALOG_ENTRIES {
        return Err(ProtocolError::InvalidValue("too many applications"));
    }
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let id = reader.string()?;
        let title = reader.string()?;
        let label = reader.string()?;
        let summary = reader.string()?;
        let version = reader.string()?;
        let minimum_cobalt_version = reader.string()?;
        let glyph = glyph_at(reader.u8()?, protocol)
            .ok_or(ProtocolError::InvalidValue("application glyph"))?;
        let capability_count = usize::from(reader.u8()?);
        if capability_count > MAX_APP_CAPABILITIES {
            return Err(ProtocolError::InvalidValue(
                "too many application capabilities",
            ));
        }
        let mut capabilities = Vec::with_capacity(capability_count);
        for _ in 0..capability_count {
            capabilities.push(reader.string()?);
        }
        let installed_version = match reader.u8()? {
            0 => None,
            1 => Some(reader.string()?),
            _ => return Err(ProtocolError::InvalidValue("installed application flag")),
        };
        let entry = AppInfo {
            id,
            title,
            label,
            summary,
            version,
            minimum_cobalt_version,
            glyph,
            capabilities,
            installed_version,
        };
        validate_app_info(&entry)?;
        entries.push(entry);
    }
    Ok(DeviceResult::Apps { entries })
}

fn decode_audio_result(reader: &mut Reader<'_>) -> Result<DeviceResult, ProtocolError> {
    let available = read_boolean(reader, "audio available")?;
    let state = AudioPlaybackState::try_from(reader.u8()?)?;
    let position_ms = reader.u32()?;
    let duration_ms = reader.u32()?;
    let volume = reader.u8()?;
    if volume > 100 || position_ms > duration_ms && duration_ms != 0 {
        return Err(ProtocolError::InvalidValue("audio state"));
    }
    Ok(DeviceResult::Audio {
        available,
        state,
        position_ms,
        duration_ms,
        volume,
    })
}

fn encoded_screen_len(
    screen: &Screen,
    depth: usize,
    count: &mut usize,
    version: u8,
) -> Result<usize, ProtocolError> {
    if screen.nodes.len() > MAX_NODES {
        return Err(ProtocolError::TooManyNodes);
    }
    let mut length = 8;
    if let Some(top_bar) = &screen.top_bar {
        // Four for the identifier and one for how many controls the bar
        // carries. The flag byte saying there is a bar at all is in the base
        // length above, which is paid whether there is one or not.
        add_encoded_len(&mut length, 5)?;
        add_encoded_len(&mut length, encoded_string_len(&top_bar.title)?)?;
        for action in &top_bar.actions {
            add_encoded_len(&mut length, encoded_bar_action_len(action)?)?;
        }
    }
    // One flag byte, plus two action identifiers when the screen asked for
    // tap-to-turn and a third when it also asked for a middle column.
    add_encoded_len(&mut length, 1)?;
    if let Some(turns) = &screen.page_turns {
        add_encoded_len(&mut length, 8)?;
        if turns.menu.is_some() {
            add_encoded_len(&mut length, 4)?;
        }
        // A flag, plus the page and the total when there is one.
        add_encoded_len(&mut length, 1)?;
        if turns.position.is_some() {
            add_encoded_len(&mut length, 4)?;
        }
    }
    // One flag byte, plus an action identifier when the screen asked to hear
    // about a finger held still on it.
    add_encoded_len(&mut length, 1)?;
    if screen.hold.is_some() {
        add_encoded_len(&mut length, 4)?;
    }
    if let Some(actions) = screen.pinch {
        if version < PINCH_VERSION
            || actions.zoom_in.is_reserved()
            || actions.zoom_out.is_reserved()
        {
            return Err(ProtocolError::InvalidValue("pinch actions"));
        }
        add_encoded_len(&mut length, 8)?;
    }
    // A bit in the flag byte already counted, and the wash's colour after it.
    if screen.sweep {
        if version < SWEEP_VERSION {
            return Err(ProtocolError::InvalidValue("sweep flag"));
        }
        add_encoded_len(&mut length, 1)?;
    }
    // One flag byte for first refusal on the runtime's Back control, one for a
    // text size this screen asks for in place of the reader's own, and one for
    // whether its text is a book rather than an interface, and one for an
    // optional runtime-held publisher font.
    add_encoded_len(&mut length, 4)?;
    if screen.reading_font.is_some() {
        add_encoded_len(&mut length, 4)?;
    }
    if let Some(nav_bar) = &screen.nav_bar {
        if nav_bar.destinations.len() > u8::MAX as usize {
            return Err(ProtocolError::TooManyNodes);
        }
        add_encoded_len(&mut length, 6)?;
        for destination in &nav_bar.destinations {
            add_encoded_len(&mut length, encoded_bar_action_len(destination)?)?;
        }
    }
    // One flag byte for the pinned control, plus its node, action and label
    // when there is one and no bar has already claimed the band.
    add_encoded_len(&mut length, 1)?;
    if let Some(bottom) = &screen.bottom_action {
        if screen.nav_bar.is_none() {
            add_encoded_len(&mut length, 4)?;
            add_encoded_len(&mut length, encoded_bar_action_len(&bottom.action)?)?;
            if let Some(beside) = bottom
                .beside
                .as_ref()
                .filter(|_| version >= BOTTOM_PAIR_VERSION)
            {
                add_encoded_len(&mut length, encoded_bar_action_len(beside)?)?;
            }
        }
    }
    for node in &screen.nodes {
        add_encoded_len(&mut length, encoded_node_len(node, depth, count, version)?)?;
        if version >= BOOK_TYPE_VERSION {
            add_encoded_len(&mut length, book_type::length(node, screen)?)?;
            if let Node::Heading { id, .. } = node {
                add_encoded_len(
                    &mut length,
                    encoded_spans_len(screen.runs.get(id).map_or(&[], Vec::as_slice), version)?,
                )?;
            }
        }
    }
    // The presence flag, and when there is one: the id, the kind, the anchor a
    // popover names, the title and the count of its nodes.
    add_encoded_len(&mut length, 1)?;
    if let Some(overlay) = &screen.overlay {
        add_encoded_len(&mut length, 7)?;
        match overlay.kind {
            kobo_ui::OverlayKind::Popover { .. } => add_encoded_len(&mut length, 4)?,
            kobo_ui::OverlayKind::Dialog { .. } if version >= FINE_TYPE_VERSION => {
                add_encoded_len(&mut length, 4)?;
            }
            kobo_ui::OverlayKind::Modal | kobo_ui::OverlayKind::Dialog { .. } => {}
        }
        add_encoded_len(&mut length, encoded_string_len(&overlay.title)?)?;
        for node in &overlay.nodes {
            add_encoded_len(&mut length, encoded_node_len(node, depth, count, version)?)?;
        }
    }
    // The accent, on protocols that carry one.
    if version >= ACCENT_VERSION {
        add_encoded_len(&mut length, 1)?;
    }
    Ok(length)
}

fn picture_link_bytes(
    links: &[kobo_ui::PictureLink],
    source: (u32, u32),
    version: u8,
) -> Result<usize, ProtocolError> {
    if links.is_empty() {
        return Ok(0);
    }
    if version < BROWSER_BAR_VERSION
        || links.len() > kobo_ui::MAX_PICTURE_LINKS
        || links
            .iter()
            .any(|link| link.action.is_reserved() || !link.fits(source))
    {
        return Err(ProtocolError::InvalidValue("picture links"));
    }
    Ok(1 + 20 * links.len())
}

// One exhaustive match over every node kind. Splitting it would only move
// arms out of reach of the compiler's exhaustiveness check, which is the one
// thing making it impossible to add a node and forget the wire format. The
// arms stay in enum order and are never merged by coincidentally equal sizes,
// because reading this beside the enum is how the two are kept in step.
#[allow(clippy::too_many_lines, clippy::match_same_arms)]
fn encoded_node_len(
    node: &Node,
    depth: usize,
    count: &mut usize,
    version: u8,
) -> Result<usize, ProtocolError> {
    if depth > MAX_DEPTH {
        return Err(ProtocolError::TooDeep);
    }
    *count = count.checked_add(1).ok_or(ProtocolError::TooManyNodes)?;
    if *count > MAX_NODES {
        return Err(ProtocolError::TooManyNodes);
    }

    let length = match node {
        // The tag, the id, the text, and one byte for the heading's level.
        Node::Heading { text, .. } => {
            let mut length = 6;
            add_encoded_len(&mut length, encoded_string_len(text)?)?;
            length
        }
        Node::Secondary { text, .. } => {
            let mut length = 5;
            add_encoded_len(&mut length, encoded_string_len(text)?)?;
            length
        }
        Node::Text { text, links, .. } => {
            // id, the text, the count, then an action and two offsets each.
            let mut length = 6;
            add_encoded_len(&mut length, encoded_string_len(text)?)?;
            for _ in links.iter().take(kobo_ui::MAX_TEXT_LINKS) {
                add_encoded_len(&mut length, 12)?;
            }
            length
        }
        Node::RichText {
            text,
            spans,
            links,
            selection,
            formulae,
            ..
        } => {
            let mut length = 5;
            add_encoded_len(&mut length, encoded_string_len(text)?)?;
            add_encoded_len(&mut length, encoded_spans_len(spans, version)?)?;
            add_encoded_len(&mut length, 9 + 1 + 1)?;
            if version >= BOOK_TYPE_VERSION {
                add_encoded_len(&mut length, 1)?; // Additional hyphenation dictionary.
            }
            if version >= FINE_TYPE_VERSION {
                // The block indent and the initial's line count.
                add_encoded_len(&mut length, 3)?;
            }
            for _ in links.iter().take(kobo_ui::MAX_TEXT_LINKS) {
                add_encoded_len(&mut length, 12)?;
            }
            if selection.is_some() {
                add_encoded_len(&mut length, 12)?;
            }
            add_encoded_len(&mut length, 1)?;
            for _ in formulae.iter().take(kobo_ui::MAX_INLINE_FORMULAE) {
                add_encoded_len(&mut length, 20)?;
            }
            length
        }
        Node::Section {
            title, value, link, ..
        } => {
            // Protocol 11 ends after the optional value. Protocol 12 adds a
            // second flag and the optional trailing destination.
            let mut length = if version < FOLIO_VERSION { 6 } else { 7 };
            add_encoded_len(&mut length, encoded_string_len(title)?)?;
            if let Some(value) = value {
                add_encoded_len(&mut length, encoded_string_len(value)?)?;
            }
            if version < FOLIO_VERSION && link.is_some() {
                return Err(ProtocolError::InvalidValue("protocol 12 section link"));
            }
            if let Some(link) = link {
                add_encoded_len(&mut length, 4)?;
                add_encoded_len(&mut length, encoded_string_len(&link.label)?)?;
            }
            length
        }
        Node::Quote { text, fold, .. } => {
            // id, depth, role, whether it folds, then the text. A fold costs
            // seven more: the action, whether it is shut, and the count.
            let mut length = 8 + if fold.is_some() { 7 } else { 0 };
            add_encoded_len(&mut length, encoded_string_len(text)?)?;
            length
        }
        Node::Button { label, .. } => {
            // tag, id, action, state, emphasis, then the label.
            let mut length = 11;
            add_encoded_len(&mut length, encoded_string_len(label)?)?;
            length
        }
        Node::Card { children, .. } => {
            if children.len() > MAX_NODES {
                return Err(ProtocolError::TooManyNodes);
            }
            let mut length = 7;
            for child in children {
                add_encoded_len(
                    &mut length,
                    encoded_node_len(child, depth + 1, count, version)?,
                )?;
            }
            length
        }
        Node::Field {
            value,
            placeholder,
            clear,
            label,
            hint,
            error,
            kind,
            ..
        } => {
            // id, the action, the clear flag, then the two strings. A clear
            // action costs four more.
            let mut length = 10;
            add_encoded_len(&mut length, encoded_string_len(value)?)?;
            add_encoded_len(&mut length, encoded_string_len(placeholder)?)?;
            if clear.is_some() {
                add_encoded_len(&mut length, 4)?;
            }
            // Protocol 16 adds the kind and three flagged strings.
            if version < CONTROLS_VERSION {
                if label.is_some() || hint.is_some() || error.is_some() || *kind != FieldKind::Text
                {
                    return Err(ProtocolError::InvalidValue("protocol 16 field"));
                }
            } else {
                add_encoded_len(&mut length, 4)?;
                for text in [label, hint, error].into_iter().flatten() {
                    add_encoded_len(&mut length, encoded_string_len(text)?)?;
                }
            }
            length
        }
        Node::Chips { chips, .. } => {
            // id, the count, then an action, a selected flag and a label each.
            let mut length = 6;
            for chip in chips.iter().take(kobo_ui::MAX_CHIPS) {
                add_encoded_len(&mut length, 5)?;
                add_encoded_len(&mut length, encoded_string_len(&chip.label)?)?;
            }
            length
        }
        Node::Tabs { tabs, .. } => {
            // id, the count, the selection, then an action and a label each.
            let mut length = 7;
            for tab in tabs.iter().take(kobo_ui::MAX_TABS) {
                add_encoded_len(&mut length, 4)?;
                add_encoded_len(&mut length, encoded_string_len(&tab.label)?)?;
            }
            length
        }
        Node::Facts { entries, .. } => {
            // id, the count, then a label and a value for each pair.
            let mut length = 7;
            for (label, value) in entries.iter().take(kobo_ui::MAX_FACTS) {
                add_encoded_len(&mut length, encoded_string_len(label)?)?;
                add_encoded_len(&mut length, encoded_string_len(value)?)?;
            }
            length
        }
        Node::Band { slots, .. } => {
            // id, the alignment, the slot count, then each slot's width token
            // and the node inside it. A fixed width costs two more bytes.
            let mut length = 7;
            for slot in slots.iter().take(kobo_ui::MAX_BAND_SLOTS) {
                add_encoded_len(&mut length, 1)?;
                if matches!(slot.width, kobo_ui::SlotWidth::Fixed(_)) {
                    add_encoded_len(&mut length, 2)?;
                }
                add_encoded_len(&mut length, 2)?;
                for node in &slot.nodes {
                    add_encoded_len(
                        &mut length,
                        encoded_node_len(node, depth + 1, count, version)?,
                    )?;
                }
            }
            length
        }
        Node::Divider { .. } => 5,
        // One tag byte, not a length. This was 9 while the node still carried
        // a raw i32, which over-reserved the frame by three bytes and tripped
        // the encoder's own length assertion in debug builds.
        Node::Spacer { .. } => 6,
        // Tag and identifier and nothing else: a flex carries no value.
        Node::Flex { .. } => 5,
        Node::Progress { .. } => 6,
        Node::PagedList { items, .. } => {
            if items.len() > MAX_NODES {
                return Err(ProtocolError::TooManyNodes);
            }
            let mut length = 9;
            for item in items {
                add_encoded_len(&mut length, encoded_string_len(item)?)?;
            }
            length
        }
        Node::PencilBoard { board, .. } => pencil::encoded_len(board, version)?,
        Node::Board { surface, .. } => board::encoded_len(surface, version)?,
        Node::Grid { cells, square, .. } => {
            let numbered = cells.iter().any(|cell| cell.corner.is_some());
            if numbered
                && (version < 14
                    || !square
                    || cells
                        .iter()
                        .any(|c| c.corner.is_some_and(|n| n == 0 || n > 99)))
            {
                return Err(ProtocolError::InvalidValue("numbered board"));
            }
            if cells.len() > u8::MAX as usize {
                return Err(ProtocolError::TooManyNodes);
            }
            // Tag, id, columns, square flag and count.
            let mut length = 8;
            for cell in cells {
                add_encoded_len(&mut length, 4)?;
                add_encoded_len(&mut length, encoded_string_len(&cell.label)?)?;
                add_encoded_len(&mut length, if cell.glyph.is_some() { 2 } else { 1 })?;
                if version >= 13 {
                    add_encoded_len(&mut length, 1)?;
                }
                if numbered {
                    add_encoded_len(&mut length, 1)?;
                }
            }
            length
        }
        Node::Rows { rows, .. } => {
            if rows.len() > u8::MAX as usize {
                return Err(ProtocolError::TooManyNodes);
            }
            let mut length = 6;
            for row in rows {
                // Four bytes of action, the fixed-width lead, one of state,
                // one saying whether a trailing value follows and one saying
                // whether an overflow action does, then the strings.
                add_encoded_len(&mut length, 7 + ROW_LEAD_LEN)?;
                add_encoded_len(&mut length, encoded_string_len(&row.title)?)?;
                add_encoded_len(&mut length, encoded_string_len(&row.summary)?)?;
                if let Some(trailing) = &row.trailing {
                    add_encoded_len(&mut length, encoded_string_len(trailing)?)?;
                }
                if row.menu.is_some() {
                    add_encoded_len(&mut length, 4)?;
                }
                // Protocol 16 adds a flagged button and a flagged badge.
                if version < CONTROLS_VERSION {
                    if row.button.is_some() || row.badge.is_some() || row.state.is_check() {
                        return Err(ProtocolError::InvalidValue("protocol 16 row"));
                    }
                } else {
                    add_encoded_len(&mut length, 2)?;
                    if let Some(button) = &row.button {
                        add_encoded_len(&mut length, encoded_bar_action_len(button)?)?;
                    }
                    if row.badge.is_some() {
                        add_encoded_len(&mut length, 4)?;
                    }
                }
            }
            length
        }
        Node::TileGrid { tiles, shape, .. } => {
            if tiles.len() > u8::MAX as usize {
                return Err(ProtocolError::TooManyNodes);
            }
            if version < FOLIO_VERSION && matches!(shape, TileShape::Card) {
                return Err(ProtocolError::InvalidValue("protocol 12 tile shape"));
            }
            let mut length = 7;
            for tile in tiles {
                add_encoded_len(&mut length, 7)?;
                add_encoded_len(&mut length, encoded_string_len(&tile.label)?)?;
                add_encoded_len(&mut length, encoded_string_len(&tile.badge)?)?;
                add_encoded_len(&mut length, encoded_string_len(&tile.subtitle)?)?;
                if version < FOLIO_VERSION {
                    if !tile.value.is_empty() {
                        return Err(ProtocolError::InvalidValue("protocol 12 tile value"));
                    }
                    if tile.menu.is_some() {
                        return Err(ProtocolError::InvalidValue("protocol 12 tile menu"));
                    }
                } else {
                    add_encoded_len(&mut length, encoded_string_len(&tile.value)?)?;
                    add_encoded_len(&mut length, 1)?;
                    if tile.menu.is_some() {
                        add_encoded_len(&mut length, 4)?;
                    }
                }
                if tile.picture.is_some() {
                    add_encoded_len(&mut length, 12)?;
                }
            }
            length
        }
        Node::PageRail { .. } if version < FOLIO_VERSION => {
            return Err(ProtocolError::InvalidValue("protocol 12 page rail"));
        }
        Node::PageRail { .. } => 9,
        Node::Picture { links, source, .. } => 20 + picture_link_bytes(links, *source, version)?,
        Node::Table { rows, weights, .. } => {
            if rows.len() > u8::MAX as usize || weights.len() > u8::MAX as usize {
                return Err(ProtocolError::TooManyNodes);
            }
            let mut length = 7;
            add_encoded_len(&mut length, weights.len().saturating_mul(2))?;
            for row in rows {
                if row.cells.len() > u8::MAX as usize {
                    return Err(ProtocolError::TooManyNodes);
                }
                add_encoded_len(&mut length, 2)?;
                for (column, cell) in row.cells.iter().enumerate() {
                    add_encoded_len(&mut length, encoded_string_len(cell)?)?;
                    if version >= BOOK_TYPE_VERSION && !row.spans.is_empty() {
                        let spans = row.spans.get(column).map_or(&[][..], Vec::as_slice);
                        add_encoded_len(&mut length, encoded_spans_len(spans, version)?)?;
                    }
                }
            }
            length
        }
        Node::Stepper {
            label, less, more, ..
        } => {
            let mut length = 8;
            add_encoded_len(&mut length, encoded_string_len(label)?)?;
            add_encoded_len(&mut length, encoded_bar_action_len(less)?)?;
            add_encoded_len(&mut length, encoded_bar_action_len(more)?)?;
            length
        }
        Node::Choice {
            prompt,
            options,
            freeform,
            ..
        } => {
            if options.len() > u8::MAX as usize {
                return Err(ProtocolError::TooManyNodes);
            }
            let mut length = 8;
            add_encoded_len(&mut length, encoded_string_len(prompt)?)?;
            for option in options {
                add_encoded_len(&mut length, encoded_bar_action_len(option)?)?;
            }
            if let Some(freeform) = freeform {
                add_encoded_len(&mut length, 4)?;
                add_encoded_len(&mut length, encoded_string_len(&freeform.placeholder)?)?;
            }
            length
        }
        Node::Banner {
            text,
            level,
            action,
            ..
        } => {
            let mut length = 6;
            add_encoded_len(&mut length, encoded_string_len(text)?)?;
            // Protocol 16 adds two levels and a flagged action.
            if version < CONTROLS_VERSION {
                if action.is_some() || matches!(level, BannerLevel::Success | BannerLevel::Error) {
                    return Err(ProtocolError::InvalidValue("protocol 16 banner"));
                }
            } else {
                add_encoded_len(&mut length, 1)?;
                if let Some(action) = action {
                    add_encoded_len(&mut length, encoded_bar_action_len(action)?)?;
                }
            }
            length
        }
        Node::Skeleton { .. } => 6,
        Node::Splash {
            glyph,
            title,
            summary,
            ..
        } => {
            let mut length = 6;
            if glyph.is_some() {
                add_encoded_len(&mut length, 1)?;
            }
            add_encoded_len(&mut length, encoded_string_len(title)?)?;
            add_encoded_len(&mut length, encoded_string_len(summary)?)?;
            length
        }
        Node::Activity {
            label,
            progress,
            cancel,
            transferred,
            failure,
            ..
        } => {
            let mut length = 7;
            add_encoded_len(&mut length, encoded_string_len(label)?)?;
            if progress.is_some() {
                add_encoded_len(&mut length, 1)?;
            }
            // A flag, plus the received count and a flagged total.
            add_encoded_len(&mut length, 1)?;
            if let Some((_, total)) = transferred {
                add_encoded_len(&mut length, 9)?;
                if total.is_some() {
                    add_encoded_len(&mut length, 8)?;
                }
            }
            add_encoded_len(&mut length, 1)?;
            if let Some(failure) = failure {
                add_encoded_len(&mut length, 1)?;
                add_encoded_len(&mut length, encoded_string_len(&failure.reason)?)?;
            }
            if let Some(cancel) = cancel {
                add_encoded_len(&mut length, encoded_bar_action_len(cancel)?)?;
            }
            length
        }
        Node::Terminal {
            rows,
            cursor,
            styles,
            ..
        } => {
            if rows.len() > MAX_TERMINAL_ROWS {
                return Err(ProtocolError::TooManyNodes);
            }
            let mut length = 6;
            if version >= TERMINAL_STYLE_VERSION && terminal_styled(styles) {
                for index in 0..rows.len() {
                    let runs = styles.get(index).map_or(&[][..], Vec::as_slice);
                    add_encoded_len(&mut length, 1)?;
                    for run in runs.iter().take(MAX_TERMINAL_RUNS) {
                        add_encoded_len(
                            &mut length,
                            5 + terminal_colour_len(run.style.foreground)
                                + terminal_colour_len(run.style.background),
                        )?;
                    }
                }
            }
            for row in rows {
                if row.chars().count() > MAX_TERMINAL_COLUMNS {
                    return Err(ProtocolError::FrameTooLarge);
                }
                add_encoded_len(&mut length, encoded_string_len(row)?)?;
            }
            add_encoded_len(&mut length, 1)?;
            if cursor.is_some() {
                add_encoded_len(&mut length, 4)?;
            }
            length
        }
        Node::Toggle { .. }
        | Node::SelectionBar { .. }
        | Node::Options { .. }
        | Node::Code { .. }
        | Node::Steps { .. }
            if version < CONTROLS_VERSION =>
        {
            return Err(ProtocolError::InvalidValue("protocol 16 control"));
        }
        Node::Toggle { label, summary, .. } => {
            // Tag, id, action, a flag byte, then the two strings.
            let mut length = 10;
            add_encoded_len(&mut length, encoded_string_len(label)?)?;
            add_encoded_len(&mut length, encoded_string_len(summary)?)?;
            length
        }
        Node::SelectionBar { actions, .. } => {
            // Tag, id, the count, how many verbs, then each verb.
            let mut length = 10;
            for action in actions.iter().take(kobo_ui::MAX_SELECTION_ACTIONS) {
                add_encoded_len(&mut length, encoded_bar_action_len(action)?)?;
            }
            length
        }
        Node::Options {
            prompt, options, ..
        } => {
            // Tag, id, the prompt, how many options, then an action and two
            // strings each, then the selection, the page and the two pager
            // actions.
            let mut length = 7;
            add_encoded_len(&mut length, encoded_string_len(prompt)?)?;
            for option in options.iter().take(kobo_ui::MAX_OPTIONS) {
                add_encoded_len(&mut length, 4)?;
                add_encoded_len(&mut length, encoded_string_len(&option.label)?)?;
                add_encoded_len(&mut length, encoded_string_len(&option.summary)?)?;
            }
            add_encoded_len(&mut length, 12)?;
            length
        }
        Node::Code {
            payload, caption, ..
        } => {
            if payload.len() > kobo_ui::MAX_CODE_BYTES {
                return Err(ProtocolError::InvalidValue("code payload"));
            }
            let mut length = 5;
            add_encoded_len(&mut length, encoded_string_len(payload)?)?;
            add_encoded_len(&mut length, encoded_string_len(caption)?)?;
            length
        }
        Node::Steps { total, labels, .. } => {
            if *total == 0
                || usize::from(*total) > kobo_ui::MAX_STEPS
                || !(labels.is_empty() || labels.len() == usize::from(*total))
            {
                return Err(ProtocolError::InvalidValue("steps"));
            }
            // Tag, id, the step, the total, how many labels, then each one.
            let mut length = 8;
            for label in labels {
                add_encoded_len(&mut length, encoded_string_len(label)?)?;
            }
            length
        }
    };
    if length > MAX_FRAME_LEN {
        return Err(ProtocolError::FrameTooLarge);
    }
    Ok(length)
}

fn encoded_string_len(text: &str) -> Result<usize, ProtocolError> {
    if text.len() > MAX_STRING_LEN || u16::try_from(text.len()).is_err() {
        return Err(ProtocolError::StringTooLarge);
    }
    Ok(2 + text.len())
}

fn encoded_body_len(text: &str) -> Result<usize, ProtocolError> {
    if text.len() > MAX_POST_BODY_LEN {
        return Err(ProtocolError::StringTooLarge);
    }
    Ok(4 + text.len())
}

fn add_encoded_len(total: &mut usize, additional: usize) -> Result<(), ProtocolError> {
    *total = total
        .checked_add(additional)
        .filter(|length| *length <= MAX_FRAME_LEN)
        .ok_or(ProtocolError::FrameTooLarge)?;
    Ok(())
}

/// # Errors
///
/// Returns an error for an unsupported, malformed, or oversized frame.
// One arm per message type. Splitting the table would put the wire tags in a
// different place from the lengths they have to agree with, which is the one
// thing this function exists to keep together.
#[allow(clippy::too_many_lines)]
pub fn decode(bytes: &[u8]) -> Result<Frame, ProtocolError> {
    if bytes.len() < HEADER_LEN {
        return Err(ProtocolError::Truncated);
    }

    if bytes[..4] != MAGIC {
        return Err(ProtocolError::BadMagic);
    }
    let version = bytes[4];
    if !accepted_version(version) {
        return Err(ProtocolError::UnsupportedVersion(bytes[4]));
    }
    let payload_len = u32::from_be_bytes([bytes[6], bytes[7], bytes[8], bytes[9]]) as usize;
    if payload_len > payload_limit(bytes[5]) {
        return Err(ProtocolError::FrameTooLarge);
    }
    if bytes.len() != HEADER_LEN + payload_len {
        return Err(ProtocolError::LengthMismatch);
    }
    let request_id = u32::from_be_bytes([bytes[10], bytes[11], bytes[12], bytes[13]]);
    let mut reader = Reader::new(&bytes[HEADER_LEN..]);
    let message = match bytes[5] {
        1 => Message::Hello {
            name: reader.string()?,
        },
        2 => Message::Welcome {
            width: reader.u16()?,
            height: reader.u16()?,
            pixels_per_inch: reader.u16()?,
            text_scale: TextScale::from_wire(reader.u8()?)
                .ok_or(ProtocolError::InvalidValue("text scale"))?,
            colour_panel: if version >= ACCENT_VERSION {
                match reader.u8()? {
                    0 => false,
                    1 => true,
                    _ => return Err(ProtocolError::InvalidValue("colour panel flag")),
                }
            } else {
                false
            },
            plays_audio: if version >= PLAYS_AUDIO_VERSION {
                match reader.u8()? {
                    0 => false,
                    1 => true,
                    _ => return Err(ProtocolError::InvalidValue("audio flag")),
                }
            } else {
                true
            },
        },
        3 => {
            let mut count = 0;
            Message::SetScreen(decode_screen(&mut reader, 0, &mut count, version)?)
        }
        36 if version < FOLIO_VERSION => {
            return Err(ProtocolError::UnknownMessageType(36));
        }
        36 => Message::SetOrientation(
            Orientation::from_wire(reader.u8()?)
                .ok_or(ProtocolError::InvalidValue("orientation"))?,
        ),
        4 => Message::Action {
            action: ActionId(reader.u32()?),
        },
        26 => {
            let action = ActionId(reader.u32()?);
            let context = reader.u64()?;
            let start = reader.u32()?;
            let end = reader.u32()?;
            if start >= end {
                return Err(ProtocolError::InvalidValue("text hold range"));
            }
            Message::TextHold {
                action,
                context,
                start,
                end,
            }
        }
        48 if version >= SWEEP_VERSION => {
            let action = ActionId(reader.u32()?);
            let start = kobo_ui::TextSelection {
                context: reader.u64()?,
                offset: reader.u32()?,
            };
            let end = kobo_ui::TextSelection {
                context: reader.u64()?,
                offset: reader.u32()?,
            };
            let sweep = kobo_ui::TextSweep { start, end };
            if !sweep.is_valid() {
                return Err(ProtocolError::InvalidValue("text sweep range"));
            }
            Message::TextSweep { action, sweep }
        }
        5 => Message::Log {
            level: LogLevel::try_from(reader.u8()?)?,
            message: reader.string()?,
        },
        6 => Message::Exit,
        12 => Message::Launch {
            name: reader.string()?,
        },
        7 => Message::DeviceRequest(decode_device_request(&mut reader, version)?),
        8 => Message::DeviceResult(decode_device_result(&mut reader, version)?),
        9 => {
            let task = TaskId(reader.u32()?);
            let work = match reader.u8()? {
                0 => {
                    let url = reader.string()?;
                    if url.len() > MAX_TASK_URL_LEN {
                        return Err(ProtocolError::StringTooLarge);
                    }
                    let offset = reader.u32()?;
                    // Clamped here rather than trusted, so a task cannot
                    // declare a ceiling larger than the transport can carry
                    // and then be surprised when the answer will not fit.
                    let max_bytes = reader.u32()?;
                    let credential = take_credential(&mut reader)?;
                    let count = usize::from(reader.u8()?);
                    if count > MAX_HEADERS {
                        return Err(ProtocolError::InvalidValue("too many headers"));
                    }
                    let mut headers = Vec::with_capacity(count);
                    for _ in 0..count {
                        let header = Header::new(reader.string()?, reader.string()?);
                        if !header.is_well_formed() {
                            return Err(ProtocolError::InvalidValue("request header"));
                        }
                        headers.push(header);
                    }
                    Task::Fetch {
                        url,
                        offset,
                        max_bytes: min(max_bytes, answer_limit(&headers)),
                        credential,
                        headers,
                    }
                }
                kind @ (5 | 6)
                    if version >= PDF_VERSION && (kind == 5 || version >= PDF_REGION_VERSION) =>
                {
                    let id = reader.string()?;
                    let shelf = read_boolean(&mut reader, "PDF shelf")?;
                    let page = reader.u32()?;
                    let width = reader.u16()?;
                    let height = reader.u16()?;
                    let work = if kind == 5 {
                        Task::PdfPage {
                            id,
                            shelf,
                            page,
                            width,
                            height,
                            pane: reader.u8()?,
                            colour: read_boolean(&mut reader, "PDF colour")?,
                        }
                    } else {
                        Task::PdfRegion {
                            id,
                            shelf,
                            page,
                            width,
                            height,
                            edges: [reader.u16()?, reader.u16()?, reader.u16()?, reader.u16()?],
                            colour: read_boolean(&mut reader, "PDF colour")?,
                        }
                    };
                    if !work.is_sendable() {
                        return Err(ProtocolError::InvalidValue("PDF page"));
                    }
                    work
                }
                1 => Task::ReadFile {
                    path: reader.string()?,
                },
                2 => Task::Sleep {
                    seconds: reader.u32()?,
                },
                kind @ (3 | 4) => {
                    let method = if kind == 4 {
                        if version < UPDATE_TASK_VERSION {
                            return Err(ProtocolError::InvalidValue("task kind"));
                        }
                        Some(match reader.u8()? {
                            0 => UpdateMethod::Put,
                            1 => UpdateMethod::Patch,
                            _ => return Err(ProtocolError::InvalidValue("update method")),
                        })
                    } else {
                        None
                    };
                    let url = reader.string()?;
                    let limit = if method.is_some() {
                        MAX_URL_LEN
                    } else {
                        MAX_TASK_URL_LEN
                    };
                    if url.len() > limit {
                        return Err(ProtocolError::StringTooLarge);
                    }
                    let body = reader.long_string()?;
                    let content_type = reader.string()?;
                    let credential = take_credential(&mut reader)?;
                    let count = usize::from(reader.u8()?);
                    if count > MAX_HEADERS {
                        return Err(ProtocolError::InvalidValue("too many headers"));
                    }
                    let mut headers = Vec::with_capacity(count);
                    for _ in 0..count {
                        let header = Header::new(reader.string()?, reader.string()?);
                        if !header.is_well_formed() {
                            return Err(ProtocolError::InvalidValue("request header"));
                        }
                        headers.push(header);
                    }
                    let limit = if method.is_none() && is_exchange(&headers) {
                        answer_limit(&headers)
                    } else {
                        MAX_TASK_BYTES_U32
                    };
                    let max_bytes = min(reader.u32()?, limit);
                    if let Some(method) = method {
                        Task::Update {
                            method,
                            url,
                            body,
                            content_type,
                            credential,
                            headers,
                            max_bytes,
                        }
                    } else {
                        Task::Post {
                            url,
                            body,
                            content_type,
                            credential,
                            headers,
                            max_bytes,
                        }
                    }
                }
                _ => return Err(ProtocolError::InvalidValue("task kind")),
            };
            Message::Spawn { task, work }
        }
        10 => Message::Cancel {
            task: TaskId(reader.u32()?),
        },
        11 => {
            let task = TaskId(reader.u32()?);
            let outcome = match reader.u8()? {
                0 => {
                    let length = reader.u32()? as usize;
                    if length > MAX_LARGE_ANSWER as usize {
                        return Err(ProtocolError::FrameTooLarge);
                    }
                    TaskOutcome::Completed(reader.take(length)?.to_vec())
                }
                1 => TaskOutcome::Failed(decode_task_error(&mut reader)?),
                2 => TaskOutcome::Cancelled,
                _ => return Err(ProtocolError::InvalidValue("task outcome")),
            };
            Message::TaskOutcome { task, outcome }
        }
        13 => Message::StoreRequest(match reader.u8()? {
            0 => {
                let key = reader.string()?;
                let length = reader.u32()? as usize;
                if length > MAX_STORE_VALUE {
                    return Err(ProtocolError::FrameTooLarge);
                }
                StoreRequest::Save {
                    key,
                    value: reader.take(length)?.to_vec(),
                }
            }
            1 => StoreRequest::Load {
                key: reader.string()?,
            },
            2 => StoreRequest::Forget {
                key: reader.string()?,
            },
            3 => StoreRequest::List,
            4 => {
                let name = reader.string()?;
                let offset = reader.u32()?;
                let last = match reader.u8()? {
                    0 => false,
                    1 => true,
                    _ => return Err(ProtocolError::InvalidValue("shelf finished flag")),
                };
                let length = reader.u32()? as usize;
                if length > MAX_SHELF_CHUNK {
                    return Err(ProtocolError::FrameTooLarge);
                }
                StoreRequest::ShelfWrite {
                    name,
                    offset,
                    bytes: reader.take(length)?.to_vec(),
                    last,
                }
            }
            5 => StoreRequest::ShelfRead {
                name: reader.string()?,
                offset: reader.u32()?,
                length: reader.u32()?,
            },
            6 => StoreRequest::ShelfRemove {
                name: reader.string()?,
            },
            7 => StoreRequest::ShelfList,
            _ => return Err(ProtocolError::InvalidValue("store request")),
        }),
        14 => Message::StoreResult(match reader.u8()? {
            0 => StoreResult::Saved {
                key: reader.string()?,
            },
            1 => {
                let key = reader.string()?;
                let value = match reader.u8()? {
                    0 => None,
                    1 => {
                        let length = reader.u32()? as usize;
                        if length > MAX_STORE_VALUE {
                            return Err(ProtocolError::FrameTooLarge);
                        }
                        Some(reader.take(length)?.to_vec())
                    }
                    _ => return Err(ProtocolError::InvalidValue("stored value")),
                };
                StoreResult::Loaded { key, value }
            }
            2 => StoreResult::Forgotten {
                key: reader.string()?,
            },
            3 => {
                let count = reader.u16()? as usize;
                // Both namespaces, because a listing names every key an
                // application holds and a cache key is one of those.
                if count > MAX_LISTED_KEYS {
                    return Err(ProtocolError::FrameTooLarge);
                }
                let mut keys = Vec::with_capacity(count);
                for _ in 0..count {
                    keys.push(reader.string()?);
                }
                StoreResult::Keys(keys)
            }
            4 => StoreResult::Denied(StoreError::try_from(reader.u8()?)?),
            5 => StoreResult::ShelfWritten {
                name: reader.string()?,
                size: reader.u32()?,
            },
            6 => {
                let name = reader.string()?;
                let offset = reader.u32()?;
                let size = reader.u32()?;
                let length = reader.u32()? as usize;
                if length > MAX_SHELF_CHUNK {
                    return Err(ProtocolError::FrameTooLarge);
                }
                StoreResult::ShelfRead {
                    name,
                    offset,
                    bytes: reader.take(length)?.to_vec(),
                    size,
                }
            }
            7 => StoreResult::ShelfRemoved {
                name: reader.string()?,
            },
            8 => {
                let count = reader.u16()? as usize;
                if count > MAX_STORE_KEYS {
                    return Err(ProtocolError::FrameTooLarge);
                }
                let mut blobs = Vec::with_capacity(count);
                for _ in 0..count {
                    let name = reader.string()?;
                    blobs.push((name, reader.u32()?));
                }
                StoreResult::Shelf(blobs)
            }
            _ => return Err(ProtocolError::InvalidValue("store result")),
        }),
        15 => Message::Lifecycle(match reader.u8()? {
            0 => Lifecycle::Foreground,
            1 => Lifecycle::Background,
            _ => return Err(ProtocolError::InvalidValue("lifecycle state")),
        }),
        16 => Message::ShellRequest(match reader.u8()? {
            0 => ShellRequest::Open {
                columns: reader.u16()?,
                rows: reader.u16()?,
            },
            1 => ShellRequest::Input(read_shell_bytes(&mut reader)?),
            2 => ShellRequest::Resize {
                columns: reader.u16()?,
                rows: reader.u16()?,
            },
            3 => ShellRequest::Close,
            _ => return Err(ProtocolError::InvalidValue("shell request")),
        }),
        17 => Message::ShellEvent(match reader.u8()? {
            0 => ShellEvent::Opened,
            1 => ShellEvent::Output(read_shell_bytes(&mut reader)?),
            2 => ShellEvent::Closed {
                status: i32::from_ne_bytes(reader.u32()?.to_ne_bytes()),
            },
            3 => ShellEvent::Refused(ShellError::try_from(reader.u8()?)?),
            _ => return Err(ProtocolError::InvalidValue("shell event")),
        }),
        tag @ (18 | 28) => {
            let format = if tag == 18 {
                PictureFormat::Grey
            } else {
                PictureFormat::Rgb
            };
            let handle = PictureHandle(reader.u32()?);
            let width = reader.u32()?;
            let height = reader.u32()?;
            let expected = picture_len(width, height, format)?;
            if expected > MAX_INLINE_PICTURE_BYTES {
                return Err(ProtocolError::FrameTooLarge);
            }
            let pixels = reader.take(expected)?.to_vec();
            Message::PutPicture {
                handle,
                width,
                height,
                format,
                pixels,
            }
        }
        19 => Message::DropPicture {
            handle: PictureHandle(reader.u32()?),
        },
        tag @ (20 | 29) => {
            let format = if tag == 20 {
                PictureFormat::Grey
            } else {
                PictureFormat::Rgb
            };
            let handle = PictureHandle(reader.u32()?);
            let width = reader.u32()?;
            let height = reader.u32()?;
            let expected = picture_len(width, height, format)?;
            if expected == 0 || expected > MAX_PICTURE_BYTES {
                return Err(ProtocolError::FrameTooLarge);
            }
            Message::BeginPicture {
                handle,
                width,
                height,
                format,
            }
        }
        21 => {
            let handle = PictureHandle(reader.u32()?);
            let offset = reader.u32()?;
            let length = reader.remaining();
            if length == 0 || length > MAX_PICTURE_CHUNK_BYTES {
                return Err(ProtocolError::FrameTooLarge);
            }
            let end = usize::try_from(offset)
                .ok()
                .and_then(|offset| offset.checked_add(length))
                .ok_or(ProtocolError::FrameTooLarge)?;
            if end > MAX_PICTURE_BYTES {
                return Err(ProtocolError::FrameTooLarge);
            }
            Message::PictureChunk {
                handle,
                offset,
                pixels: reader.take(length)?.to_vec(),
            }
        }
        22 => Message::CommitPicture {
            handle: PictureHandle(reader.u32()?),
        },
        23 => Message::CoverChanged {
            magnet_present: read_boolean(&mut reader, "cover magnet present")?,
        },
        27 => Message::PageTurn {
            forward: read_boolean(&mut reader, "page turn direction")?,
        },
        24 => {
            let handle = FontHandle(reader.u32()?);
            let name = reader.string()?;
            let length = reader.remaining();
            if length == 0 || length > MAX_FONT_BYTES {
                return Err(ProtocolError::FrameTooLarge);
            }
            Message::PutFont {
                handle,
                name,
                bytes: reader.take(length)?.to_vec(),
            }
        }
        25 => Message::DropFont {
            handle: FontHandle(reader.u32()?),
        },
        41 if version >= NOTICES_VERSION => {
            Message::Notices(notices::read_list(&mut reader, version)?)
        }
        42 if version >= NOTICES_VERSION => {
            let id = reader.string()?;
            if !valid_library_id(&id) {
                return Err(ProtocolError::InvalidValue("library id"));
            }
            Message::OpenDocument { id }
        }
        43 if version >= KEYBOARD_VERSION => Message::Key(keys::read(&mut reader)?),
        44 if version >= KEYBOARD_VERSION => Message::ListenForKeys {
            listening: read_boolean(&mut reader, "listening for keys")?,
        },
        45 if version >= HOLD_VERSION => Message::WatchOrientation {
            watching: read_boolean(&mut reader, "watching the orientation")?,
        },
        46 if version >= HOLD_VERSION => Message::Held {
            orientation: match reader.u8()? {
                0 => None,
                held => Some(
                    Orientation::from_wire(held - 1)
                        .ok_or(ProtocolError::InvalidValue("held orientation"))?,
                ),
            },
        },
        47 if version >= SIDEWAYS_TURN_VERSION => Message::TurnSideways {
            turn: match reader.u8()? {
                0 => LandscapeTurn::Clockwise,
                1 => LandscapeTurn::CounterClockwise,
                _ => return Err(ProtocolError::InvalidValue("sideways turn")),
            },
        },
        tag @ (37..=40) if version >= SUSPEND_VERSION => {
            let generation = reader.u64()?;
            if generation == 0 {
                return Err(ProtocolError::InvalidValue("suspend generation"));
            }
            match tag {
                37 => Message::PrepareSuspend { generation },
                38 => Message::SuspendReady {
                    generation,
                    ready: read_boolean(&mut reader, "suspend ready")?,
                },
                40 => Message::ScheduledWake {
                    occurrence: generation,
                },
                _ => Message::Resume {
                    generation,
                    reason: WakeReason::from_wire(reader.u8()?)
                        .ok_or(ProtocolError::InvalidValue("wake reason"))?,
                },
            }
        }
        value => return Err(ProtocolError::UnknownMessageType(value)),
    };
    if !reader.is_finished() {
        return Err(ProtocolError::LengthMismatch);
    }
    Ok(Frame {
        version,
        request_id,
        message,
    })
}

/// Writes one complete frame to a reliable byte stream.
///
/// # Errors
///
/// Returns a protocol error for an invalid frame or an I/O error from the
/// destination.
pub fn write_to<W: Write>(writer: &mut W, frame: &Frame) -> Result<(), StreamError> {
    // The bytes of an answer go out from where they are. Put into a frame
    // first, a script of ten megabytes was in memory twice.
    if let Message::TaskOutcome {
        task,
        outcome: TaskOutcome::Completed(bytes),
    } = &frame.message
    {
        if !accepted_version(frame.version) {
            return Err(ProtocolError::UnsupportedVersion(frame.version).into());
        }
        let payload = task_outcome_len(&TaskOutcome::Completed(Vec::new()))? + bytes.len();
        if payload > payload_limit(TASK_OUTCOME) {
            return Err(ProtocolError::FrameTooLarge.into());
        }
        let mut head = Vec::with_capacity(HEADER_LEN + ANSWER_HEAD);
        head.extend_from_slice(&MAGIC);
        head.extend_from_slice(&[frame.version, TASK_OUTCOME]);
        push_u32(&mut head, wire_len(payload)?);
        push_u32(&mut head, frame.request_id);
        push_u32(&mut head, task.0);
        head.push(0);
        push_u32(&mut head, wire_len(bytes.len())?);
        writer.write_all(&head)?;
        writer.write_all(bytes)?;
        writer.flush()?;
        return Ok(());
    }
    let bytes = encode(frame)?;
    writer.write_all(&bytes)?;
    writer.flush()?;
    Ok(())
}

fn wire_len(length: usize) -> Result<u32, ProtocolError> {
    u32::try_from(length).map_err(|_| ProtocolError::FrameTooLarge)
}

/// Reads a completed task's payload into the memory its bytes will stay in.
/// `None`, with what was read put into `bytes`, when it is something else.
fn read_answer<R: Read>(
    reader: &mut R,
    payload_len: usize,
    bytes: &mut Vec<u8>,
) -> Result<Option<Message>, StreamError> {
    let mut head = [0_u8; ANSWER_HEAD];
    if payload_len < ANSWER_HEAD {
        return Ok(None);
    }
    reader.read_exact(&mut head)?;
    let mut fields = Reader::new(&head);
    let task = TaskId(fields.u32()?);
    if fields.u8()? != 0 || fields.u32()? as usize != payload_len - ANSWER_HEAD {
        bytes.extend_from_slice(&head);
        return Ok(None);
    }
    let mut answer = vec![0; payload_len - ANSWER_HEAD];
    reader.read_exact(&mut answer)?;
    Ok(Some(Message::TaskOutcome {
        task,
        outcome: TaskOutcome::Completed(answer),
    }))
}

/// Reads one bounded frame from a reliable byte stream.
///
/// # Errors
///
/// Returns an I/O error when the frame is truncated and a protocol error when
/// its header or payload is invalid.
pub fn read_from<R: Read>(reader: &mut R) -> Result<Frame, StreamError> {
    let mut header = [0_u8; HEADER_LEN];
    reader.read_exact(&mut header)?;
    if header[..4] != MAGIC {
        return Err(ProtocolError::BadMagic.into());
    }
    if !accepted_version(header[4]) {
        return Err(ProtocolError::UnsupportedVersion(header[4]).into());
    }
    let payload_len = u32::from_be_bytes([header[6], header[7], header[8], header[9]]) as usize;
    if payload_len > payload_limit(header[5]) {
        return Err(ProtocolError::FrameTooLarge.into());
    }
    let mut bytes = header.to_vec();
    if header[5] == TASK_OUTCOME {
        if let Some(message) = read_answer(reader, payload_len, &mut bytes)? {
            return Ok(Frame {
                version: header[4],
                request_id: u32::from_be_bytes([header[10], header[11], header[12], header[13]]),
                message,
            });
        }
    }
    let read = bytes.len();
    bytes.resize(HEADER_LEN + payload_len, 0);
    reader.read_exact(&mut bytes[read..])?;
    Ok(decode(&bytes)?)
}

/// Writes the bar, and whether the shell may keep it out of sight.
///
/// The presence byte already discriminated, so asking for an auto-hiding bar
/// sets a bit in it rather than adding a byte to every screen ever encoded.
/// A screen that does not ask encodes exactly the bytes it always did, which
/// is what keeps published payloads identical across versions.
fn encode_top_bar(
    output: &mut Vec<u8>,
    top_bar: Option<&TopBar>,
    auto_hide: bool,
    version: u8,
) -> Result<(), ProtocolError> {
    let auto_hide = auto_hide && version >= AUTO_HIDDEN_TOP_BAR_VERSION;
    let Some(top_bar) = top_bar else {
        output.push(if auto_hide { 2 } else { 0 });
        return Ok(());
    };
    output.push(if auto_hide { 3 } else { 1 });
    push_u32(output, top_bar.id.0);
    push_string(output, &top_bar.title)?;
    // A count rather than a flag. One control was the whole shape of this bar
    // until a reading screen needed the type size and the front light kept
    // apart, and a flag byte cannot grow into two without every peer
    // disagreeing about what the next byte is.
    let actions = &top_bar.actions[..min(top_bar.actions.len(), MAX_BAR_ACTIONS)];
    output.push(u8::try_from(actions.len()).unwrap_or(0));
    for action in actions {
        encode_bar_action(output, action, version)?;
    }
    Ok(())
}

#[allow(clippy::too_many_lines)]
fn encode_screen(
    output: &mut Vec<u8>,
    screen: &Screen,
    depth: usize,
    count: &mut usize,
    version: u8,
) -> Result<(), ProtocolError> {
    push_u32(output, screen.id);
    // Bars are encoded as presence flags outside the node list, mirroring the
    // in-memory shape. A screen with two nav bars is not a frame this format
    // can express, so no validation is needed to reject one.
    encode_top_bar(
        output,
        screen.top_bar.as_ref(),
        screen.auto_hide_top_bar,
        version,
    )?;
    match &screen.nav_bar {
        None => output.push(0),
        Some(nav_bar) => {
            // Refused here as well as on the way in. A bar of one destination
            // is a bar that says nothing about where else the reader could go,
            // and the decoder has always rejected it, so an application that
            // built one encoded happily, killed the runtime's reader thread on
            // arrival, and then sat waiting forever for an event from a
            // connection nobody was reading any more. Failing at the encoder
            // turns that into an error the application sees immediately.
            if nav_bar.destinations.len() < MIN_NAV_DESTINATIONS {
                return Err(ProtocolError::InvalidValue("nav bar destinations"));
            }
            // The presence flag doubles as the style, rather than costing a
            // byte of its own: 1 is a bar of destinations, 2 a bar of verbs.
            output.push(match nav_bar.style {
                BarStyle::Navigation => 1,
                BarStyle::Actions => 2,
                BarStyle::BrowserCompact => {
                    if version < BROWSER_BAR_VERSION {
                        return Err(ProtocolError::InvalidValue("nav bar style"));
                    }
                    3
                }
            });
            push_u32(output, nav_bar.id.0);
            let len = u8::try_from(nav_bar.destinations.len())
                .map_err(|_| ProtocolError::TooManyNodes)?;
            output.push(len);
            // 255 is the "no destination is current" sentinel. A bar can never
            // have that many destinations (the length above is a byte and the
            // panel clamps to a handful) so the value is safely out of band,
            // and it has to be expressible: without it a bar of actions is
            // forced to claim one of them is where the reader is.
            output.push(match nav_bar.selected {
                Some(selected) => u8::try_from(selected)
                    .map_err(|_| ProtocolError::InvalidValue("nav bar selection"))?
                    .min(NAV_SELECTION_NONE - 1),
                None => NAV_SELECTION_NONE,
            });
            for destination in &nav_bar.destinations {
                encode_bar_action(output, destination, version)?;
            }
        }
    }
    // Written after the bar and never instead of it, so a peer decoding an
    // older screen reads a zero here and carries on. The two are mutually
    // exclusive by construction rather than by agreement: a screen that
    // somehow carries both sends only the bar, because that is what the
    // reserved band was measured for.
    match &screen.bottom_action {
        Some(bottom) if screen.nav_bar.is_none() => {
            let beside = bottom
                .beside
                .as_ref()
                .filter(|_| version >= BOTTOM_PAIR_VERSION);
            output.push(if beside.is_some() { 2 } else { 1 });
            push_u32(output, bottom.id.0);
            encode_bar_action(output, &bottom.action, version)?;
            if let Some(beside) = beside {
                encode_bar_action(output, beside, version)?;
            }
        }
        _ => output.push(0),
    }
    match &screen.page_turns {
        None => output.push(0),
        Some(turns) => {
            // Two shapes rather than an action identifier of zero for "no
            // menu": zero is a legitimate hash, and a screen whose middle
            // column silently did nothing would be indistinguishable from one
            // whose middle column asked for a control the application forgot
            // to answer.
            output.push(if turns.menu.is_some() { 2 } else { 1 });
            push_u32(output, turns.previous.0);
            push_u32(output, turns.next.0);
            if let Some(menu) = turns.menu {
                push_u32(output, menu.0);
            }
            match turns.position {
                Some((page, of)) => {
                    output.push(1);
                    push_u16(output, page);
                    push_u16(output, of);
                }
                None => output.push(0),
            }
        }
    }
    output.push(
        u8::from(screen.hold.is_some())
            | (u8::from(screen.pinch.is_some()) << 1)
            | (u8::from(screen.sweep) << 2),
    );
    if let Some(hold) = screen.hold {
        push_u32(output, hold.0);
    }
    if let Some(actions) = screen.pinch {
        push_u32(output, actions.zoom_in.0);
        push_u32(output, actions.zoom_out.0);
    }
    if screen.sweep {
        output.push(screen.sweep_tint.map_or(0, kobo_ui::Accent::wire_value));
    }
    output.push(u8::from(screen.owns_back));
    // Zero means inherit, so a screen that says nothing keeps the reader's own
    // setting and the byte costs nothing to leave alone.
    output.push(screen.text_scale.map_or(0, |scale| scale.wire_value() + 1));
    output.push(
        if screen.reading && screen.book_margins && version >= SWEEP_VERSION {
            2
        } else {
            u8::from(screen.reading)
        },
    );
    match screen.reading_font {
        None => output.push(0),
        Some(handle) => {
            output.push(1);
            push_u32(output, handle.0);
        }
    }
    push_u16(
        output,
        u16::try_from(screen.nodes.len()).map_err(|_| ProtocolError::TooManyNodes)?,
    );
    for node in &screen.nodes {
        encode_node(output, node, depth, count, version)?;
        // Book headings keep their level in the node and their publisher
        // face and alignment in the screen's run map.
        if version >= BOOK_TYPE_VERSION {
            book_type::encode(output, node, screen)?;
            if let Node::Heading { id, text, .. } = node {
                encode_spans(
                    output,
                    text,
                    screen.runs.get(id).map_or(&[], Vec::as_slice),
                    version,
                )?;
            }
        }
    }
    // Last, and after the node count, so the nodes are read the same way with
    // or without one. An overlay's nodes are counted against the same budget
    // as the screen's: a dialogue is not a way to smuggle another screen's
    // worth of nodes past the limit.
    match &screen.overlay {
        None => output.push(0),
        Some(overlay) => {
            output.push(1);
            push_u32(output, overlay.id.0);
            match overlay.kind {
                kobo_ui::OverlayKind::Modal => output.push(0),
                kobo_ui::OverlayKind::Popover { anchor } => {
                    output.push(1);
                    push_u32(output, anchor.0);
                }
                // Protocol 18. An older runtime is sent a plain modal, which
                // draws its own cross beside the dialogue's way out: one
                // control too many, and nothing missing.
                kobo_ui::OverlayKind::Dialog { dismiss } => {
                    if version >= FINE_TYPE_VERSION {
                        if dismiss.is_reserved() {
                            return Err(ProtocolError::InvalidValue("dialogue dismissal"));
                        }
                        output.push(2);
                        push_u32(output, dismiss.0);
                    } else {
                        output.push(0);
                    }
                }
            }
            push_string(output, &overlay.title)?;
            push_u16(
                output,
                u16::try_from(overlay.nodes.len()).map_err(|_| ProtocolError::TooManyNodes)?,
            );
            for node in &overlay.nodes {
                encode_node(output, node, depth, count, version)?;
            }
        }
    }
    // Last of all, and only on a protocol that has a reading for it. An
    // application built against an earlier protocol never sends one, and a
    // screen encoded at an earlier protocol on behalf of one is written
    // exactly as it was, accent or no accent.
    if version >= ACCENT_VERSION {
        output.push(screen.accent.chosen().map_or(0, Accent::wire_value));
    }
    Ok(())
}

fn encode_bar_action(
    output: &mut Vec<u8>,
    action: &BarAction,
    version: u8,
) -> Result<(), ProtocolError> {
    push_u32(output, action.action.0);
    // The mark travels with every bar action rather than only the top bar's.
    // It used to be encoded beside the top bar alone, on the reasoning that a
    // word is what a control is everywhere else; the bottom band disagreed as
    // soon as it had to say "Return to Kobo reader" in a slot a third of a
    // panel wide.
    match action.glyph {
        None => output.push(0),
        Some(glyph) => {
            output.push(1);
            output.push(glyph_tag(glyph, version));
        }
    }
    push_string(output, &action.label)
}

/// Four for the identifier, one flag for whether it carries a mark, one more
/// naming the mark, and the label.
fn encoded_bar_action_len(action: &BarAction) -> Result<usize, ProtocolError> {
    let mut length = 5;
    if action.glyph.is_some() {
        add_encoded_len(&mut length, 1)?;
    }
    add_encoded_len(&mut length, encoded_string_len(&action.label)?)?;
    Ok(length)
}

fn decode_bar_action(reader: &mut Reader<'_>, version: u8) -> Result<BarAction, ProtocolError> {
    let action = ActionId(reader.u32()?);
    // The runtime owns going back, so an application is not allowed to name
    // that identifier. Rejecting it here means a hostile frame cannot forge a
    // control the reader is entitled to trust.
    if action.is_reserved() {
        return Err(ProtocolError::InvalidValue("reserved action id"));
    }
    let glyph = match reader.u8()? {
        0 => None,
        1 => Some(glyph_at(reader.u8()?, version).ok_or(ProtocolError::InvalidValue("bar glyph"))?),
        _ => return Err(ProtocolError::InvalidValue("bar glyph flag")),
    };
    Ok(BarAction {
        action,
        label: reader.string()?,
        glyph,
    })
}

// One exhaustive match over every node kind. Splitting it would only move
// arms out of reach of the compiler's exhaustiveness check, which is the one
// thing making it impossible to add a node and forget the wire format.
fn text_presentation_byte(style: kobo_ui::TextPresentation) -> u8 {
    u8::from(style.strong)
        | (u8::from(style.emphasis) << 1)
        | (u8::from(style.underline) << 2)
        | (u8::from(style.superscript) << 3)
        | (u8::from(style.subscript) << 4)
        | (u8::from(style.highlighted) << 5)
        | (u8::from(style.muted) << 6)
}

/// The accent a run's highlight is washed in, when the frame can say so.
///
/// Only a highlighted run has a wash to colour, and only a runtime from
/// [`SWEEP_VERSION`] reads the byte that names it. Anything older is sent the
/// run as it always was and draws the grey wash it always drew: a colour is
/// not worth refusing a page of a book over.
fn highlight_tint(style: kobo_ui::TextPresentation, version: u8) -> Option<kobo_ui::Accent> {
    style
        .tint
        .filter(|_| style.highlighted && version >= SWEEP_VERSION)
}

/// Bit seven of a run's style byte: one more byte follows, naming the tint.
const TINTED: u8 = 0x80;

fn text_presentation_from_byte(value: u8) -> Result<kobo_ui::TextPresentation, ProtocolError> {
    if value & !0x7f != 0 {
        return Err(ProtocolError::InvalidValue("rich text style"));
    }
    Ok(kobo_ui::TextPresentation {
        strong: value & 1 != 0,
        emphasis: value & 2 != 0,
        underline: value & 4 != 0,
        superscript: value & 8 != 0,
        subscript: value & 16 != 0,
        highlighted: value & 32 != 0,
        muted: value & 64 != 0,
        // The wire carries one style byte and the byte is full: the run's ink,
        // its authored wash and its fixed-advance request have no bit here.
        // (A highlight's tint is the exception, and is read by the caller
        // from the byte after this one.) They stay at
        // their defaults, which is how every run already decodes, so a
        // document that travelled the protocol renders exactly as it did
        // before those fields existed. The browser builds its nodes in process
        // and is not affected; giving ink a wire representation is a protocol
        // version change and is not part of this addition.
        ..kobo_ui::TextPresentation::default()
    })
}

fn encoded_spans_len(spans: &[kobo_ui::RichTextSpan], version: u8) -> Result<usize, ProtocolError> {
    if spans.len() > kobo_ui::MAX_RICH_TEXT_SPANS {
        return Err(ProtocolError::TooManyNodes);
    }
    // Two bytes for the count, then two offsets and one style byte per run.
    let mut length = 2 + spans.len() * 9;
    for span in spans {
        let style = span.presentation;
        length += usize::from(highlight_tint(style, version).is_some());
        if version >= BOOK_TYPE_VERSION {
            length += 1 + 4 * usize::from(style.book_font.is_some());
        }
    }
    Ok(length)
}

fn encode_spans(
    output: &mut Vec<u8>,
    text: &str,
    spans: &[kobo_ui::RichTextSpan],
    version: u8,
) -> Result<(), ProtocolError> {
    if spans.len() > kobo_ui::MAX_RICH_TEXT_SPANS {
        return Err(ProtocolError::TooManyNodes);
    }
    push_u16(
        output,
        u16::try_from(spans.len()).map_err(|_| ProtocolError::TooManyNodes)?,
    );
    for span in spans {
        if span.start >= span.end
            || span.end > text.len()
            || !text.is_char_boundary(span.start)
            || !text.is_char_boundary(span.end)
        {
            return Err(ProtocolError::InvalidValue("rich text span"));
        }
        push_u32(
            output,
            u32::try_from(span.start).map_err(|_| ProtocolError::FrameTooLarge)?,
        );
        push_u32(
            output,
            u32::try_from(span.end).map_err(|_| ProtocolError::FrameTooLarge)?,
        );
        let tint = highlight_tint(span.presentation, version);
        output.push(
            text_presentation_byte(span.presentation) | if tint.is_some() { TINTED } else { 0 },
        );
        if let Some(tint) = tint {
            output.push(tint.wire_value());
        }
        if version >= BOOK_TYPE_VERSION {
            let style = span.presentation;
            output.push(
                u8::from(style.small_caps)
                    | (u8::from(style.code) << 1)
                    | (u8::from(style.book_font.is_some()) << 2)
                    | (u8::from(style.strikethrough) << 3)
                    | match style.task {
                        None => 0,
                        Some(false) => 16,
                        Some(true) => 32,
                    }
                    | match style.cell_alignment {
                        kobo_ui::ParagraphAlignment::Center => 64,
                        kobo_ui::ParagraphAlignment::End => 128,
                        _ => 0,
                    },
            );
            if let Some(font) = style.book_font {
                push_u32(output, font.0);
            }
        }
    }

    Ok(())
}

mod book_type;

fn decode_spans(
    reader: &mut Reader<'_>,
    text: &str,
    version: u8,
) -> Result<Vec<kobo_ui::RichTextSpan>, ProtocolError> {
    let span_count = usize::from(reader.u16()?);
    if span_count > kobo_ui::MAX_RICH_TEXT_SPANS {
        return Err(ProtocolError::TooManyNodes);
    }
    let mut spans = Vec::with_capacity(span_count);
    for _ in 0..span_count {
        let start = reader.u32()? as usize;
        let end = reader.u32()? as usize;
        let byte = reader.u8()?;
        let mut style = text_presentation_from_byte(byte & !TINTED)?;
        if byte & TINTED != 0 {
            // The bit was refused outright before it meant anything,
            // and on a run with nothing to colour it still is. The
            // byte it announces must name an accent: unlike a
            // screen's, which an unknown value turns grey, this one
            // is only ever written when there is a colour to write.
            if version < SWEEP_VERSION || !style.highlighted {
                return Err(ProtocolError::InvalidValue("rich text style"));
            }
            style.tint = Some(
                kobo_ui::Accent::from_wire(reader.u8()?)
                    .ok_or(ProtocolError::InvalidValue("highlight tint"))?,
            );
        }
        if version >= BOOK_TYPE_VERSION {
            let flags = reader.u8()?;
            style.strikethrough = flags & 8 != 0;
            style.task = match flags & 48 {
                0 => None,
                16 => Some(false),
                32 => Some(true),
                _ => return Err(ProtocolError::InvalidValue("task state")),
            };
            style.cell_alignment = match flags & 192 {
                0 => kobo_ui::ParagraphAlignment::Start,
                64 => kobo_ui::ParagraphAlignment::Center,
                128 => kobo_ui::ParagraphAlignment::End,
                _ => return Err(ProtocolError::InvalidValue("cell alignment")),
            };
            style.small_caps = flags & 1 != 0;
            style.code = flags & 2 != 0;
            if flags & 4 != 0 {
                style.book_font = Some(FontHandle(reader.u32()?));
            }
        }
        if start >= end
            || end > text.len()
            || !text.is_char_boundary(start)
            || !text.is_char_boundary(end)
        {
            return Err(ProtocolError::InvalidValue("rich text span"));
        }
        spans.push(kobo_ui::RichTextSpan {
            start,
            end,
            presentation: style,
        });
    }

    Ok(spans)
}

#[allow(clippy::too_many_lines)]
fn encode_node(
    output: &mut Vec<u8>,
    node: &Node,
    depth: usize,
    count: &mut usize,
    version: u8,
) -> Result<(), ProtocolError> {
    if depth > MAX_DEPTH {
        return Err(ProtocolError::TooDeep);
    }
    *count += 1;
    if *count > MAX_NODES {
        return Err(ProtocolError::TooManyNodes);
    }
    match node {
        Node::Heading { id, text, level } => {
            output.push(1);
            push_u32(output, id.0);
            push_string(output, text)?;
            output.push(*level);
        }
        Node::Text { id, text, links } => {
            let links = &links[..links.len().min(kobo_ui::MAX_TEXT_LINKS)];
            output.push(2);
            push_u32(output, id.0);
            push_string(output, text)?;
            output.push(u8::try_from(links.len()).map_err(|_| ProtocolError::TooManyNodes)?);
            for link in links {
                push_u32(output, link.action.0);
                push_u32(output, u32::try_from(link.start).unwrap_or(u32::MAX));
                push_u32(output, u32::try_from(link.end).unwrap_or(u32::MAX));
            }
        }
        Node::RichText {
            id,
            text,
            spans,
            links,
            presentation,
            selection,
            formulae,
        } => {
            output.push(28);
            push_u32(output, id.0);
            push_string(output, text)?;
            encode_spans(output, text, spans, version)?;
            let alignment = match presentation.alignment {
                kobo_ui::ParagraphAlignment::Start => 0,
                kobo_ui::ParagraphAlignment::Center => 1,
                kobo_ui::ParagraphAlignment::End => 2,
                kobo_ui::ParagraphAlignment::Justify => 3,
            };
            let wrapping = if version >= SWEEP_VERSION {
                match presentation.wrapping {
                    kobo_ui::Wrapping::LineByLine => 0,
                    kobo_ui::Wrapping::Hyphenated(kobo_ui::Hyphenation::UsEnglish) => 2,
                    kobo_ui::Wrapping::Hyphenated(kobo_ui::Hyphenation::BritishEnglish) => 3,
                    // Older peers use whole-word balancing for unknown dictionaries.
                    kobo_ui::Wrapping::WholeParagraph | kobo_ui::Wrapping::Hyphenated(_) => 1,
                }
            } else {
                0
            };
            let continues = presentation.continues && version >= SWEEP_VERSION;
            let direction = match presentation.right_to_left {
                Some(rtl) if version >= BOOK_TYPE_VERSION => {
                    if rtl {
                        8
                    } else {
                        4
                    }
                }
                _ => 0,
            };
            let monospaced = presentation.monospaced && version >= BOOK_TYPE_VERSION;
            output.push(
                alignment
                    | direction
                    | (wrapping << 4)
                    | (u8::from(continues) << 6)
                    | (u8::from(monospaced) << 7),
            );
            if version >= BOOK_TYPE_VERSION {
                output.push(match presentation.wrapping {
                    kobo_ui::Wrapping::Hyphenated(kobo_ui::Hyphenation::French) => 1,
                    kobo_ui::Wrapping::Hyphenated(kobo_ui::Hyphenation::Spanish) => 2,
                    kobo_ui::Wrapping::Hyphenated(kobo_ui::Hyphenation::Italian) => 3,
                    kobo_ui::Wrapping::Hyphenated(kobo_ui::Hyphenation::Portuguese) => 4,
                    _ => 0,
                });
            }
            push_u16(output, presentation.line_height_percent);
            push_u16(output, presentation.margin_before_em);
            push_u16(output, presentation.margin_after_em);
            push_u16(
                output,
                u16::from_ne_bytes(presentation.first_line_indent_em.to_ne_bytes()),
            );
            // An older runtime reads the links next, so the block indent and
            // the initial travel only to runtimes that expect them.
            if version >= FINE_TYPE_VERSION {
                push_u16(output, presentation.start_indent_em);
                output.push(presentation.initial_lines);
            }
            let links = &links[..links.len().min(kobo_ui::MAX_TEXT_LINKS)];
            output.push(u8::try_from(links.len()).map_err(|_| ProtocolError::TooManyNodes)?);
            for link in links {
                push_u32(output, link.action.0);
                push_u32(output, u32::try_from(link.start).unwrap_or(u32::MAX));
                push_u32(output, u32::try_from(link.end).unwrap_or(u32::MAX));
            }
            match selection {
                Some(selection) => {
                    output.push(1);
                    push_u64(output, selection.context);
                    push_u32(output, selection.offset);
                }
                None => output.push(0),
            }
            let formulae = &formulae[..formulae.len().min(kobo_ui::MAX_INLINE_FORMULAE)];
            output.push(u8::try_from(formulae.len()).map_err(|_| ProtocolError::TooManyNodes)?);
            for formula in formulae {
                if formula.start >= formula.end
                    || formula.end > text.len()
                    || !text.is_char_boundary(formula.start)
                    || !text.is_char_boundary(formula.end)
                {
                    return Err(ProtocolError::InvalidValue("inline formula"));
                }
                push_u32(output, formula.handle.0);
                push_u32(
                    output,
                    u32::try_from(formula.start).map_err(|_| ProtocolError::FrameTooLarge)?,
                );
                push_u32(
                    output,
                    u32::try_from(formula.end).map_err(|_| ProtocolError::FrameTooLarge)?,
                );
                push_u32(output, formula.source.0);
                push_u32(output, formula.source.1);
            }
        }
        Node::Secondary { id, text } => {
            output.push(19);
            push_u32(output, id.0);
            push_string(output, text)?;
        }
        Node::Section {
            id,
            title,
            value,
            link,
        } => {
            output.push(21);
            push_u32(output, id.0);
            push_string(output, title)?;
            output.push(u8::from(value.is_some()));
            if let Some(value) = value {
                push_string(output, value)?;
            }
            if version < FOLIO_VERSION {
                if link.is_some() {
                    return Err(ProtocolError::InvalidValue("protocol 12 section link"));
                }
            } else {
                match link {
                    Some(link) => {
                        output.push(1);
                        push_u32(output, link.action.0);
                        push_string(output, &link.label)?;
                    }
                    None => output.push(0),
                }
            }
        }
        Node::Quote {
            id,
            depth,
            role,
            text,
            fold,
        } => {
            output.push(18);
            push_u32(output, id.0);
            output.push((*depth).min(kobo_ui::MAX_QUOTE_DEPTH));
            output.push(match role {
                kobo_ui::QuoteRole::Byline => 1,
                kobo_ui::QuoteRole::Listing(syntax) if version >= BOOK_TYPE_VERSION => {
                    3 + *syntax as u8
                }
                kobo_ui::QuoteRole::Listing(_) | kobo_ui::QuoteRole::Command
                    if version >= QUIET_TYPE_VERSION =>
                {
                    2
                }
                // A command at an earlier protocol is sent as a quotation,
                // which is what a runtime without the role drew it as.
                kobo_ui::QuoteRole::Body
                | kobo_ui::QuoteRole::Command
                | kobo_ui::QuoteRole::Listing(_) => 0,
            });
            // A flag rather than a reserved action id, because zero is a
            // perfectly ordinary action and there is no value to spare.
            if let Some(fold) = fold {
                output.push(1);
                push_u32(output, fold.action.0);
                output.push(u8::from(fold.collapsed));
                push_u16(output, fold.hidden);
            } else {
                output.push(0);
            }
            push_string(output, text)?;
        }
        Node::Button {
            id,
            action,
            label,
            state,
            emphasis,
        } => {
            output.push(3);
            push_u32(output, id.0);
            push_u32(output, action.0);
            output.push(match state {
                ControlState::Enabled => 0,
                ControlState::Disabled => 1,
            });
            output.push(match emphasis {
                kobo_ui::Emphasis::Normal => 0,
                kobo_ui::Emphasis::Primary => 1,
                kobo_ui::Emphasis::Inline => 2,
                kobo_ui::Emphasis::CompactPrimary => 3,
                kobo_ui::Emphasis::Outlined => 4,
            });
            push_string(output, label)?;
        }
        Node::Card { id, children } => {
            output.push(4);
            push_u32(output, id.0);
            push_u16(
                output,
                u16::try_from(children.len()).map_err(|_| ProtocolError::TooManyNodes)?,
            );
            for child in children {
                encode_node(output, child, depth + 1, count, version)?;
            }
        }
        Node::Field {
            id,
            action,
            value,
            placeholder,
            clear,
            label,
            hint,
            error,
            kind,
        } => {
            output.push(24);
            push_u32(output, id.0);
            push_u32(output, action.0);
            push_string(output, value)?;
            push_string(output, placeholder)?;
            match clear {
                Some(clear) => {
                    output.push(1);
                    push_u32(output, clear.0);
                }
                None => output.push(0),
            }
            // After everything protocol 15 wrote, so a field that uses none
            // of it is still the bytes it always was up to this point.
            if version < CONTROLS_VERSION {
                if label.is_some() || hint.is_some() || error.is_some() || *kind != FieldKind::Text
                {
                    return Err(ProtocolError::InvalidValue("protocol 16 field"));
                }
            } else {
                output.push(encode_field_kind(*kind));
                push_optional_string(output, label.as_deref())?;
                push_optional_string(output, hint.as_deref())?;
                push_optional_string(output, error.as_deref())?;
            }
        }
        Node::Chips { id, chips } => {
            let chips = &chips[..chips.len().min(kobo_ui::MAX_CHIPS)];
            output.push(25);
            push_u32(output, id.0);
            output.push(u8::try_from(chips.len()).map_err(|_| ProtocolError::TooManyNodes)?);
            for chip in chips {
                push_u32(output, chip.action.0);
                output.push(u8::from(chip.selected));
                push_string(output, &chip.label)?;
            }
        }
        Node::Tabs { id, tabs, selected } => {
            let tabs = &tabs[..tabs.len().min(kobo_ui::MAX_TABS)];
            output.push(26);
            push_u32(output, id.0);
            output.push(u8::try_from(tabs.len()).map_err(|_| ProtocolError::TooManyNodes)?);
            // Clamped rather than refused, for the reason the choice marker
            // gives: a selection nobody named is a caller mistake, and losing
            // the whole screen over it is worse than showing the first tab.
            output.push(u8::try_from(*selected).unwrap_or(0));
            for tab in tabs {
                push_u32(output, tab.action.0);
                push_string(output, &tab.label)?;
            }
        }
        Node::Facts { id, entries } => {
            let entries = &entries[..entries.len().min(kobo_ui::MAX_FACTS)];
            output.push(23);
            push_u32(output, id.0);
            push_u16(
                output,
                u16::try_from(entries.len()).map_err(|_| ProtocolError::TooManyNodes)?,
            );
            for (label, value) in entries {
                push_string(output, label)?;
                push_string(output, value)?;
            }
        }
        Node::Band { id, align, slots } => {
            let slots = &slots[..slots.len().min(kobo_ui::MAX_BAND_SLOTS)];
            output.push(22);
            push_u32(output, id.0);
            output.push(match align {
                kobo_ui::BandAlign::Top => 0,
                kobo_ui::BandAlign::Middle => 1,
                kobo_ui::BandAlign::Bottom => 2,
            });
            output.push(u8::try_from(slots.len()).map_err(|_| ProtocolError::TooManyNodes)?);
            for slot in slots {
                match slot.width {
                    kobo_ui::SlotWidth::Natural => output.push(0),
                    kobo_ui::SlotWidth::Fill => output.push(1),
                    kobo_ui::SlotWidth::Fixed(tenths) => {
                        output.push(2);
                        push_u16(output, tenths);
                    }
                }
                push_u16(
                    output,
                    u16::try_from(slot.nodes.len()).map_err(|_| ProtocolError::TooManyNodes)?,
                );
                for node in &slot.nodes {
                    encode_node(output, node, depth + 1, count, version)?;
                }
            }
        }
        Node::Divider { id } => {
            output.push(5);
            push_u32(output, id.0);
        }
        Node::Flex { id } => {
            output.push(27);
            push_u32(output, id.0);
        }
        Node::Spacer { id, space } => {
            output.push(6);
            push_u32(output, id.0);
            // A tag rather than a length, so the wire format cannot carry a
            // spacing that is off the scale or negative.
            output.push(match space {
                Space::Tight => 0,
                Space::Small => 1,
                Space::Medium => 2,
                Space::Large => 3,
            });
        }
        Node::Progress { id, value } => {
            output.push(7);
            push_u32(output, id.0);
            output.push(value.get());
        }
        Node::PagedList { id, page, items } => {
            if items.len() > MAX_NODES {
                return Err(ProtocolError::TooManyNodes);
            }
            output.push(8);
            push_u32(output, id.0);
            push_u16(output, *page);
            push_u16(
                output,
                u16::try_from(items.len()).map_err(|_| ProtocolError::TooManyNodes)?,
            );
            for item in items {
                push_string(output, item)?;
            }
        }
        Node::PencilBoard { id, board } => pencil::push(output, *id, board, version)?,
        Node::Board { id, surface } => board::push(output, *id, surface, version)?,
        Node::Grid {
            id,
            columns,
            square,
            cells,
        } => {
            let numbered = cells.iter().any(|cell| cell.corner.is_some());
            if numbered && (version < 14 || !square) {
                return Err(ProtocolError::InvalidValue(
                    "numbered board requires protocol 14",
                ));
            }
            output.push(if numbered { 33 } else { 15 });
            push_u32(output, id.0);
            output.push(*columns);
            output.push(u8::from(*square));
            output.push(u8::try_from(cells.len()).map_err(|_| ProtocolError::TooManyNodes)?);
            for cell in cells {
                push_u32(output, cell.action.0);
                push_string(output, &cell.label)?;
                match cell.glyph {
                    None => output.push(0),
                    Some(glyph) => {
                        output.push(1);
                        output.push(glyph_tag(glyph, version));
                    }
                }
                if cell.tone != kobo_ui::CellTone::Plain && version < CELL_TONE_VERSION {
                    return Err(ProtocolError::InvalidValue(
                        "cell tone requires protocol 17",
                    ));
                }
                if cell.tone == kobo_ui::CellTone::Struck && version < STRUCK_MARK_VERSION {
                    return Err(ProtocolError::InvalidValue(
                        "struck cell requires protocol 18",
                    ));
                }
                if version >= 13 {
                    output.push(u8::from(cell.selected) | (cell.tone.code() << 1));
                }
                if numbered {
                    let number = cell.corner.unwrap_or(0);
                    if number > 99 {
                        return Err(ProtocolError::InvalidValue("clue number"));
                    }
                    output.push(number);
                }
            }
        }
        Node::Rows { id, rows } => {
            output.push(14);
            push_u32(output, id.0);
            output.push(u8::try_from(rows.len()).map_err(|_| ProtocolError::TooManyNodes)?);
            for row in rows {
                push_u32(output, row.action.0);
                push_string(output, &row.title)?;
                push_string(output, &row.summary)?;
                push_row_lead(output, row.lead, version);
                output.push(encode_row_state(row.state));
                output.push(u8::from(row.trailing.is_some()));
                if let Some(trailing) = &row.trailing {
                    push_string(output, trailing)?;
                }
                output.push(u8::from(row.menu.is_some()));
                if let Some(menu) = row.menu {
                    push_u32(output, menu.0);
                }
                if version < CONTROLS_VERSION {
                    if row.button.is_some() || row.badge.is_some() || row.state.is_check() {
                        return Err(ProtocolError::InvalidValue("protocol 16 row"));
                    }
                } else {
                    match &row.button {
                        Some(button) => {
                            output.push(1);
                            encode_bar_action(output, button, version)?;
                        }
                        None => output.push(0),
                    }
                    match row.badge {
                        Some(count) => {
                            output.push(1);
                            push_u32(output, count);
                        }
                        None => output.push(0),
                    }
                }
            }
        }
        Node::TileGrid { id, tiles, shape } => {
            output.push(9);
            push_u32(output, id.0);
            if version < FOLIO_VERSION && matches!(shape, TileShape::Card) {
                return Err(ProtocolError::InvalidValue("protocol 12 tile shape"));
            }
            output.push(match shape {
                TileShape::Square => 0,
                TileShape::Portrait => 1,
                TileShape::Card => 2,
            });
            output.push(u8::try_from(tiles.len()).map_err(|_| ProtocolError::TooManyNodes)?);
            for tile in tiles {
                push_u32(output, tile.action.0);
                push_string(output, &tile.label)?;
                output.push(glyph_tag(tile.glyph, version));
                output.push(match tile.state {
                    TileState::Normal => 0,
                    TileState::Held => 1,
                    TileState::Unavailable => 2,
                    TileState::Busy => 3,
                });
                push_string(output, &tile.badge)?;
                push_string(output, &tile.subtitle)?;
                if version < FOLIO_VERSION {
                    if !tile.value.is_empty() {
                        return Err(ProtocolError::InvalidValue("protocol 12 tile value"));
                    }
                    if tile.menu.is_some() {
                        return Err(ProtocolError::InvalidValue("protocol 12 tile menu"));
                    }
                } else {
                    push_string(output, &tile.value)?;
                    match tile.menu {
                        Some(menu) => {
                            output.push(1);
                            push_u32(output, menu.0);
                        }
                        None => output.push(0),
                    }
                }
                match tile.picture {
                    Some(picture) => {
                        output.push(1);
                        push_u32(output, picture.handle.0);
                        push_u32(output, picture.source.0);
                        push_u32(output, picture.source.1);
                    }
                    None => output.push(0),
                }
            }
        }
        Node::PageRail { id, page, of } => {
            if version < FOLIO_VERSION {
                return Err(ProtocolError::InvalidValue("protocol 12 page rail"));
            }
            output.push(31);
            push_u32(output, id.0);
            push_u16(output, *page);
            push_u16(output, *of);
        }
        Node::Picture {
            id,
            handle,
            source,
            max_height_tenths_mm,
            framed,
            bleed,
            links,
        } => {
            picture_link_bytes(links, *source, version)?;
            output.push(17);
            push_u32(output, id.0);
            push_u32(output, handle.0);
            push_u32(output, source.0);
            push_u32(output, source.1);
            push_u16(output, *max_height_tenths_mm);
            // Older pictures keep the same byte layout. Only linked pictures carry a count.
            let bleeds = *bleed && version >= PICTURE_BLEED_VERSION;
            output.push(
                u8::from(*framed) | (u8::from(bleeds) << 1) | (u8::from(!links.is_empty()) << 2),
            );
            if !links.is_empty() {
                output.push(u8::try_from(links.len()).map_err(|_| ProtocolError::TooManyNodes)?);
                for link in links {
                    for value in [link.action.0, link.x, link.y, link.width, link.height] {
                        push_u32(output, value);
                    }
                }
            }
        }
        Node::Table { id, rows, weights } => {
            output.push(30);
            push_u32(output, id.0);
            output.push(u8::try_from(weights.len()).map_err(|_| ProtocolError::TooManyNodes)?);
            for weight in weights {
                push_u16(output, *weight);
            }
            output.push(u8::try_from(rows.len()).map_err(|_| ProtocolError::TooManyNodes)?);
            for row in rows {
                let rich = version >= BOOK_TYPE_VERSION && !row.spans.is_empty();
                output.push(u8::from(row.header) | (u8::from(rich) << 1));
                output
                    .push(u8::try_from(row.cells.len()).map_err(|_| ProtocolError::TooManyNodes)?);
                for (column, cell) in row.cells.iter().enumerate() {
                    push_string(output, cell)?;
                    if rich {
                        encode_spans(
                            output,
                            cell,
                            row.spans.get(column).map_or(&[], Vec::as_slice),
                            version,
                        )?;
                    }
                }
            }
        }
        Node::Stepper {
            id,
            label,
            less,
            more,
            less_state,
            more_state,
            fill,
        } => {
            output.push(29);
            push_u32(output, id.0);
            push_string(output, label)?;
            encode_bar_action(output, less, version)?;
            encode_bar_action(output, more, version)?;
            for state in [less_state, more_state] {
                output.push(match state {
                    ControlState::Enabled => 0,
                    ControlState::Disabled => 1,
                });
            }
            // Sent as one past the reading so that "no track" is zero, which is
            // what a peer that never asks for one produces.
            output.push(match fill {
                None => 0,
                Some(fill) => fill.min(&100).saturating_add(1),
            });
        }
        Node::Choice {
            id,
            prompt,
            options,
            selected,
            freeform,
        } => {
            output.push(10);
            push_u32(output, id.0);
            push_string(output, prompt)?;
            output.push(u8::try_from(options.len()).map_err(|_| ProtocolError::TooManyNodes)?);
            for option in options {
                encode_bar_action(output, option, version)?;
            }
            // Sent as one past the index so that "no answer yet" is zero, which
            // is what a peer that never sets it produces.
            output.push(match selected {
                Some(index) if usize::from(*index) < options.len() => index.saturating_add(1),
                _ => 0,
            });
            match freeform {
                None => output.push(0),
                Some(freeform) => {
                    output.push(1);
                    push_u32(output, freeform.action.0);
                    push_string(output, &freeform.placeholder)?;
                }
            }
        }
        Node::Banner {
            id,
            level,
            text,
            action,
        } => {
            if version < CONTROLS_VERSION
                && (action.is_some() || matches!(level, BannerLevel::Success | BannerLevel::Error))
            {
                return Err(ProtocolError::InvalidValue("protocol 16 banner"));
            }
            output.push(11);
            push_u32(output, id.0);
            output.push(match level {
                BannerLevel::Info => 0,
                BannerLevel::Attention => 1,
                BannerLevel::Success => 2,
                BannerLevel::Error => 3,
            });
            push_string(output, text)?;
            if version >= CONTROLS_VERSION {
                match action {
                    Some(action) => {
                        output.push(1);
                        encode_bar_action(output, action, version)?;
                    }
                    None => output.push(0),
                }
            }
        }
        Node::Skeleton { id, lines } => {
            output.push(12);
            push_u32(output, id.0);
            output.push(*lines);
        }
        Node::Splash {
            id,
            glyph,
            title,
            summary,
        } => {
            output.push(20);
            push_u32(output, id.0);
            match glyph {
                None => output.push(0),
                Some(glyph) => {
                    output.push(1);
                    output.push(glyph_tag(*glyph, version));
                }
            }
            push_string(output, title)?;
            push_string(output, summary)?;
        }
        Node::Activity {
            id,
            label,
            progress,
            cancel,
            transferred,
            failure,
        } => {
            output.push(13);
            push_u32(output, id.0);
            push_string(output, label)?;
            match progress {
                None => output.push(0),
                Some(progress) => {
                    output.push(1);
                    output.push(progress.get());
                }
            }
            match cancel {
                None => output.push(0),
                Some(cancel) => {
                    output.push(1);
                    encode_bar_action(output, cancel, version)?;
                }
            }
            match transferred {
                None => output.push(0),
                Some((received, total)) => {
                    output.push(1);
                    push_u64(output, *received);
                    match total {
                        None => output.push(0),
                        Some(total) => {
                            output.push(1);
                            push_u64(output, *total);
                        }
                    }
                }
            }
            match failure {
                None => output.push(0),
                Some(failure) => {
                    output.push(1);
                    output.push(u8::from(failure.resumable));
                    push_string(output, &failure.reason)?;
                }
            }
        }
        Node::Terminal {
            id,
            rows,
            cursor,
            look,
            styles,
        } => {
            if rows.len() > MAX_TERMINAL_ROWS {
                return Err(ProtocolError::TooManyNodes);
            }
            output.push(16);
            push_u32(output, id.0);
            output.push(u8::try_from(rows.len()).map_err(|_| ProtocolError::TooManyNodes)?);
            for row in rows {
                if row.chars().count() > MAX_TERMINAL_COLUMNS {
                    return Err(ProtocolError::FrameTooLarge);
                }
                push_string(output, row)?;
            }
            // The low bit is whether a cursor follows; the rest is the look,
            // so a paper terminal is written as it always was.
            let look = if version >= TERMINAL_LOOK_VERSION {
                *look as u8
            } else {
                0
            };
            let styled = version >= TERMINAL_STYLE_VERSION && terminal_styled(styles);
            let marked = if styled { TERMINAL_STYLED } else { 0 };
            match cursor {
                None => output.push(marked | (look * 2)),
                Some(caret) => {
                    output.push(marked | (look * 2 + 1));
                    push_u16(output, caret.row);
                    push_u16(output, caret.column);
                }
            }
            if styled {
                // One count per row, then its runs, so a row is found by
                // reading past the ones before it.
                for index in 0..rows.len() {
                    let runs = styles.get(index).map_or(&[][..], Vec::as_slice);
                    let runs = &runs[..runs.len().min(MAX_TERMINAL_RUNS)];
                    output
                        .push(u8::try_from(runs.len()).map_err(|_| ProtocolError::FrameTooLarge)?);
                    for run in runs {
                        push_u16(output, run.start);
                        push_u16(output, run.length);
                        push_terminal_colour(output, run.style.foreground);
                        push_terminal_colour(output, run.style.background);
                        output.push(run.style.flags);
                    }
                }
            }
        }
        Node::Toggle { .. }
        | Node::SelectionBar { .. }
        | Node::Options { .. }
        | Node::Code { .. }
        | Node::Steps { .. }
            if version < CONTROLS_VERSION =>
        {
            return Err(ProtocolError::InvalidValue("protocol 16 control"));
        }
        Node::Toggle {
            id,
            action,
            label,
            summary,
            on,
            state,
        } => {
            output.push(35);
            push_u32(output, id.0);
            push_u32(output, action.0);
            output.push(u8::from(*on) | (u8::from(!state.is_enabled()) << 1));
            push_string(output, label)?;
            push_string(output, summary)?;
        }
        Node::SelectionBar { id, count, actions } => {
            let actions = &actions[..actions.len().min(kobo_ui::MAX_SELECTION_ACTIONS)];
            output.push(36);
            push_u32(output, id.0);
            push_u32(output, *count);
            output.push(u8::try_from(actions.len()).map_err(|_| ProtocolError::TooManyNodes)?);
            for action in actions {
                encode_bar_action(output, action, version)?;
            }
        }
        Node::Options {
            id,
            prompt,
            options,
            selected,
            page,
            previous,
            next,
        } => {
            let options = &options[..options.len().min(kobo_ui::MAX_OPTIONS)];
            output.push(37);
            push_u32(output, id.0);
            push_string(output, prompt)?;
            push_u16(
                output,
                u16::try_from(options.len()).map_err(|_| ProtocolError::TooManyNodes)?,
            );
            for option in options {
                push_u32(output, option.action.0);
                push_string(output, &option.label)?;
                push_string(output, &option.summary)?;
            }
            // One past the index, so "no answer yet" is zero, as on a choice.
            push_u16(
                output,
                match selected {
                    Some(index) if usize::from(*index) < options.len() => index.saturating_add(1),
                    _ => 0,
                },
            );
            push_u16(output, *page);
            push_u32(output, previous.0);
            push_u32(output, next.0);
        }
        Node::Code {
            id,
            payload,
            caption,
        } => {
            if payload.len() > kobo_ui::MAX_CODE_BYTES {
                return Err(ProtocolError::InvalidValue("code payload"));
            }
            output.push(38);
            push_u32(output, id.0);
            push_string(output, payload)?;
            push_string(output, caption)?;
        }
        Node::Steps {
            id,
            current,
            total,
            labels,
        } => {
            if *total == 0
                || usize::from(*total) > kobo_ui::MAX_STEPS
                || !(labels.is_empty() || labels.len() == usize::from(*total))
            {
                return Err(ProtocolError::InvalidValue("steps"));
            }
            output.push(39);
            push_u32(output, id.0);
            output.push((*current).min(*total - 1));
            output.push(*total);
            output.push(u8::try_from(labels.len()).map_err(|_| ProtocolError::TooManyNodes)?);
            for label in labels {
                push_string(output, label)?;
            }
        }
    }
    Ok(())
}

const fn encode_row_state(state: RowState) -> u8 {
    match state {
        RowState::Open => 0,
        RowState::Done => 1,
        RowState::Checked => 2,
        RowState::Unchecked => 3,
        RowState::Mixed => 4,
    }
}

// Rejected rather than defaulted. A state nobody defined is a sender this
// receiver does not understand, and guessing "not done" for it would quietly
// show a finished task as outstanding. The check states exist from protocol
// 16, so an older frame naming one is refused rather than drawn as a box its
// sender never asked for.
const fn decode_row_state(tag: u8, version: u8) -> Option<RowState> {
    Some(match tag {
        0 => RowState::Open,
        1 => RowState::Done,
        2 if version >= CONTROLS_VERSION => RowState::Checked,
        3 if version >= CONTROLS_VERSION => RowState::Unchecked,
        4 if version >= CONTROLS_VERSION => RowState::Mixed,
        _ => return None,
    })
}

/// The byte a [`FieldKind`] travels as, on a field and on any request that
/// asks the runtime for text of that kind.
#[must_use]
pub const fn encode_field_kind(kind: FieldKind) -> u8 {
    match kind {
        FieldKind::Text => 0,
        FieldKind::Secret => 1,
        FieldKind::Number => 2,
        FieldKind::Address => 3,
    }
}

/// The [`FieldKind`] a byte names.
///
/// Refused rather than read as plain text, because the kind that would be
/// lost is the one that matters: a secret drawn in the clear is on the panel
/// for the next person to read.
///
/// # Errors
///
/// Returns an error for a byte that names no kind.
pub const fn decode_field_kind(tag: u8) -> Result<FieldKind, ProtocolError> {
    Ok(match tag {
        0 => FieldKind::Text,
        1 => FieldKind::Secret,
        2 => FieldKind::Number,
        3 => FieldKind::Address,
        _ => return Err(ProtocolError::InvalidValue("field kind")),
    })
}

fn store_request_len(request: &StoreRequest) -> Result<usize, ProtocolError> {
    let mut length = 1;
    match request {
        StoreRequest::Save { key, value } => {
            if value.len() > MAX_STORE_VALUE {
                return Err(ProtocolError::FrameTooLarge);
            }
            add_encoded_len(&mut length, encoded_string_len(key)?)?;
            add_encoded_len(&mut length, 4)?;
            add_encoded_len(&mut length, value.len())?;
        }
        StoreRequest::Load { key } | StoreRequest::Forget { key } => {
            add_encoded_len(&mut length, encoded_string_len(key)?)?;
        }
        StoreRequest::List | StoreRequest::ShelfList => {}
        StoreRequest::ShelfWrite { name, bytes, .. } => {
            if bytes.len() > MAX_SHELF_CHUNK {
                return Err(ProtocolError::FrameTooLarge);
            }
            add_encoded_len(&mut length, encoded_string_len(name)?)?;
            // Offset, the finished flag, and the length that precedes the
            // bytes themselves.
            add_encoded_len(&mut length, 4 + 1 + 4)?;
            add_encoded_len(&mut length, bytes.len())?;
        }
        StoreRequest::ShelfRead { name, .. } => {
            add_encoded_len(&mut length, encoded_string_len(name)?)?;
            add_encoded_len(&mut length, 4 + 4)?;
        }
        StoreRequest::ShelfRemove { name } => {
            add_encoded_len(&mut length, encoded_string_len(name)?)?;
        }
    }
    Ok(length)
}

fn store_result_len(result: &StoreResult) -> Result<usize, ProtocolError> {
    let mut length = 1;
    match result {
        StoreResult::Saved { key } | StoreResult::Forgotten { key } => {
            add_encoded_len(&mut length, encoded_string_len(key)?)?;
        }
        StoreResult::Loaded { key, value } => {
            add_encoded_len(&mut length, encoded_string_len(key)?)?;
            add_encoded_len(&mut length, 1)?;
            if let Some(value) = value {
                if value.len() > MAX_STORE_VALUE {
                    return Err(ProtocolError::FrameTooLarge);
                }
                add_encoded_len(&mut length, 4)?;
                add_encoded_len(&mut length, value.len())?;
            }
        }
        StoreResult::Keys(keys) => {
            if keys.len() > MAX_LISTED_KEYS {
                return Err(ProtocolError::FrameTooLarge);
            }
            add_encoded_len(&mut length, 2)?;
            for key in keys {
                add_encoded_len(&mut length, encoded_string_len(key)?)?;
            }
        }
        StoreResult::Denied(_) => add_encoded_len(&mut length, 1)?,
        StoreResult::ShelfWritten { name, .. } => {
            add_encoded_len(&mut length, encoded_string_len(name)?)?;
            add_encoded_len(&mut length, 4)?;
        }
        StoreResult::ShelfRemoved { name } => {
            add_encoded_len(&mut length, encoded_string_len(name)?)?;
        }
        StoreResult::ShelfRead { name, bytes, .. } => {
            if bytes.len() > MAX_SHELF_CHUNK {
                return Err(ProtocolError::FrameTooLarge);
            }
            add_encoded_len(&mut length, encoded_string_len(name)?)?;
            // Offset, whole size, and the length that precedes the bytes.
            add_encoded_len(&mut length, 4 + 4 + 4)?;
            add_encoded_len(&mut length, bytes.len())?;
        }
        StoreResult::Shelf(blobs) => {
            if blobs.len() > MAX_STORE_KEYS {
                return Err(ProtocolError::FrameTooLarge);
            }
            add_encoded_len(&mut length, 2)?;
            for (name, _) in blobs {
                add_encoded_len(&mut length, encoded_string_len(name)?)?;
                add_encoded_len(&mut length, 4)?;
            }
        }
    }
    Ok(length)
}

/// The byte a glyph travels as in a frame encoded at `version`.
///
/// An application mark sent at a protocol that predates it becomes the glyph
/// its application wore before, so a runtime that has never heard of the mark
/// still opens the frame and draws something the owner has seen before.
const fn glyph_tag(glyph: Glyph, version: u8) -> u8 {
    if version >= APP_MARK_VERSION {
        encode_glyph(glyph)
    } else {
        encode_glyph(earlier_glyph(glyph))
    }
}

/// The glyph a frame encoded at `version` names with `tag`.
///
/// Refused rather than read as the earlier glyph when an older frame names an
/// application mark, because no sender at that protocol could have meant one.
const fn glyph_at(tag: u8, version: u8) -> Option<Glyph> {
    match decode_glyph(tag) {
        Some(glyph) if version < APP_MARK_VERSION && is_app_mark(glyph) => None,
        decoded => decoded,
    }
}

/// Whether `glyph` arrived with [`APP_MARK_VERSION`], which is the same as
/// whether it has an earlier glyph to stand in for it.
const fn is_app_mark(glyph: Glyph) -> bool {
    encode_glyph(earlier_glyph(glyph)) != encode_glyph(glyph)
}

/// The glyph an application drew before it had a mark of its own.
///
/// Each mark falls back to the picture the applications it was drawn for used
/// to share, which is the picture an owner on an older runtime already knows
/// them by.
const fn earlier_glyph(glyph: Glyph) -> Glyph {
    match glyph {
        Glyph::CrosswordGrid
        | Glyph::CellGrid
        | Glyph::NoughtsCrosses
        | Glyph::CluedGrid
        | Glyph::Puzzle
        | Glyph::Remote => Glyph::Grid,
        Glyph::Dice | Glyph::BoardPieces => Glyph::Circle,
        Glyph::Question | Glyph::Mail => Glyph::Chat,
        Glyph::Swords | Glyph::Map | Glyph::Books | Glyph::BookDownload | Glyph::Stack => {
            Glyph::Book
        }
        Glyph::Flask | Glyph::LetterCheck | Glyph::Music | Glyph::Lock | Glyph::Quote => {
            Glyph::Note
        }
        Glyph::Paperclip | Glyph::Cards | Glyph::Yarn => Glyph::Bookmark,
        Glyph::Feather | Glyph::Photo => Glyph::App,
        Glyph::Binoculars => Glyph::Search,
        Glyph::CalendarCheck | Glyph::Checklist => Glyph::Check,
        Glyph::House => Glyph::Light,
        Glyph::Cutlery | Glyph::ComicPanels | Glyph::Screens => Glyph::Reader,
        Glyph::Inbox => Glyph::Rss,
        Glyph::Keyboard => Glyph::Terminal,
        Glyph::Sunrise => Glyph::Clock,
        // The bell is drawn only by a launcher that knows its runtime keeps
        // notices, which is protocol 18 at the least; an older frame never
        // carries it, and this is only the picture it would fall back to.
        Glyph::Bell => Glyph::Note,
        other => other,
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "one arm per glyph, so the wire table reads as a table"
)]
const fn encode_glyph(glyph: Glyph) -> u8 {
    match glyph {
        Glyph::App => 0,
        Glyph::Book => 1,
        Glyph::Note => 2,
        Glyph::Clock => 3,
        Glyph::Settings => 4,
        Glyph::Folder => 5,
        Glyph::Chart => 6,
        Glyph::Search => 7,
        Glyph::Wifi => 8,
        Glyph::Battery => 9,
        Glyph::Reader => 10,
        Glyph::Power => 11,
        Glyph::Grid => 12,
        Glyph::Circle => 13,
        Glyph::Check => 14,
        Glyph::Terminal => 15,
        Glyph::Chat => 16,
        Glyph::News => 17,
        Glyph::Rss => 18,
        Glyph::Light => 19,
        Glyph::Close => 20,
        Glyph::Download => 21,
        Glyph::Bookmark => 22,
        Glyph::Filter => 23,
        Glyph::Person => 24,
        Glyph::Tag => 25,
        Glyph::Globe => 26,
        Glyph::Refresh => 27,
        Glyph::More => 28,
        Glyph::Bluetooth => 29,
        Glyph::Key => 30,
        Glyph::Magnet => 31,
        Glyph::Play => 32,
        Glyph::Pause => 33,
        Glyph::Rewind30 => 34,
        Glyph::Forward30 => 35,
        Glyph::VolumeDown => 36,
        Glyph::VolumeUp => 37,
        Glyph::MoreVertical => 38,
        Glyph::Trash => 39,
        Glyph::Previous => 40,
        Glyph::Next => 41,
        Glyph::Plus => 42,
        Glyph::Headphones => 43,
        Glyph::Minus => 44,
        Glyph::ChessWhiteKing => 45,
        Glyph::ChessWhiteQueen => 46,
        Glyph::ChessWhiteRook => 47,
        Glyph::ChessWhiteBishop => 48,
        Glyph::ChessWhiteKnight => 49,
        Glyph::ChessWhitePawn => 50,
        Glyph::ChessBlackKing => 51,
        Glyph::ChessBlackQueen => 52,
        Glyph::ChessBlackRook => 53,
        Glyph::ChessBlackBishop => 54,
        Glyph::ChessBlackKnight => 55,
        Glyph::ChessBlackPawn => 56,
        Glyph::Heart => 57,
        Glyph::BlackDisc => 58,
        Glyph::WhiteDisc => 59,
        Glyph::BlackDraughtsKing => 60,
        Glyph::WhiteDraughtsKing => 61,
        Glyph::BlackDraughtsMan => 62,
        Glyph::WhiteDraughtsMan => 63,
        Glyph::BoardPoint => 64,
        Glyph::LegalPoint => 65,
        Glyph::Backspace => 66,
        Glyph::Shift => 67,
        Glyph::Mill => 68,
        Glyph::CrosswordGrid => 69,
        Glyph::CellGrid => 70,
        Glyph::NoughtsCrosses => 71,
        Glyph::CluedGrid => 72,
        Glyph::Puzzle => 73,
        Glyph::Remote => 74,
        Glyph::Dice => 75,
        Glyph::Question => 76,
        Glyph::Swords => 77,
        Glyph::Map => 78,
        Glyph::Books => 79,
        Glyph::BookDownload => 80,
        Glyph::Stack => 81,
        Glyph::Flask => 82,
        Glyph::Paperclip => 83,
        Glyph::Cards => 84,
        Glyph::Yarn => 85,
        Glyph::Music => 86,
        Glyph::Lock => 87,
        Glyph::Quote => 88,
        Glyph::Feather => 89,
        Glyph::Binoculars => 90,
        Glyph::Mail => 91,
        Glyph::CalendarCheck => 92,
        Glyph::Checklist => 93,
        Glyph::House => 94,
        Glyph::Cutlery => 95,
        Glyph::ComicPanels => 96,
        Glyph::Inbox => 97,
        Glyph::Photo => 98,
        Glyph::BoardPieces => 99,
        Glyph::LetterCheck => 100,
        Glyph::Keyboard => 101,
        Glyph::Sunrise => 102,
        Glyph::Bell => 103,
        Glyph::Screens => 104,
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "one arm per glyph, so the wire table reads as a table"
)]
const fn decode_glyph(tag: u8) -> Option<Glyph> {
    Some(match tag {
        0 => Glyph::App,
        1 => Glyph::Book,
        2 => Glyph::Note,
        3 => Glyph::Clock,
        4 => Glyph::Settings,
        5 => Glyph::Folder,
        6 => Glyph::Chart,
        7 => Glyph::Search,
        8 => Glyph::Wifi,
        9 => Glyph::Battery,
        10 => Glyph::Reader,
        11 => Glyph::Power,
        12 => Glyph::Grid,
        13 => Glyph::Circle,
        14 => Glyph::Check,
        15 => Glyph::Terminal,
        16 => Glyph::Chat,
        17 => Glyph::News,
        18 => Glyph::Rss,
        19 => Glyph::Light,
        20 => Glyph::Close,
        21 => Glyph::Download,
        22 => Glyph::Bookmark,
        23 => Glyph::Filter,
        24 => Glyph::Person,
        25 => Glyph::Tag,
        26 => Glyph::Globe,
        27 => Glyph::Refresh,
        28 => Glyph::More,
        29 => Glyph::Bluetooth,
        30 => Glyph::Key,
        31 => Glyph::Magnet,
        32 => Glyph::Play,
        33 => Glyph::Pause,
        34 => Glyph::Rewind30,
        35 => Glyph::Forward30,
        36 => Glyph::VolumeDown,
        37 => Glyph::VolumeUp,
        38 => Glyph::MoreVertical,
        39 => Glyph::Trash,
        40 => Glyph::Previous,
        41 => Glyph::Next,
        42 => Glyph::Plus,
        43 => Glyph::Headphones,
        44 => Glyph::Minus,
        45 => Glyph::ChessWhiteKing,
        46 => Glyph::ChessWhiteQueen,
        47 => Glyph::ChessWhiteRook,
        48 => Glyph::ChessWhiteBishop,
        49 => Glyph::ChessWhiteKnight,
        50 => Glyph::ChessWhitePawn,
        51 => Glyph::ChessBlackKing,
        52 => Glyph::ChessBlackQueen,
        53 => Glyph::ChessBlackRook,
        54 => Glyph::ChessBlackBishop,
        55 => Glyph::ChessBlackKnight,
        56 => Glyph::ChessBlackPawn,
        57 => Glyph::Heart,
        58 => Glyph::BlackDisc,
        59 => Glyph::WhiteDisc,
        60 => Glyph::BlackDraughtsKing,
        61 => Glyph::WhiteDraughtsKing,
        62 => Glyph::BlackDraughtsMan,
        63 => Glyph::WhiteDraughtsMan,
        64 => Glyph::BoardPoint,
        65 => Glyph::LegalPoint,
        66 => Glyph::Backspace,
        67 => Glyph::Shift,
        68 => Glyph::Mill,
        69 => Glyph::CrosswordGrid,
        70 => Glyph::CellGrid,
        71 => Glyph::NoughtsCrosses,
        72 => Glyph::CluedGrid,
        73 => Glyph::Puzzle,
        74 => Glyph::Remote,
        75 => Glyph::Dice,
        76 => Glyph::Question,
        77 => Glyph::Swords,
        78 => Glyph::Map,
        79 => Glyph::Books,
        80 => Glyph::BookDownload,
        81 => Glyph::Stack,
        82 => Glyph::Flask,
        83 => Glyph::Paperclip,
        84 => Glyph::Cards,
        85 => Glyph::Yarn,
        86 => Glyph::Music,
        87 => Glyph::Lock,
        88 => Glyph::Quote,
        89 => Glyph::Feather,
        90 => Glyph::Binoculars,
        91 => Glyph::Mail,
        92 => Glyph::CalendarCheck,
        93 => Glyph::Checklist,
        94 => Glyph::House,
        95 => Glyph::Cutlery,
        96 => Glyph::ComicPanels,
        97 => Glyph::Inbox,
        98 => Glyph::Photo,
        99 => Glyph::BoardPieces,
        100 => Glyph::LetterCheck,
        101 => Glyph::Keyboard,
        102 => Glyph::Sunrise,
        103 => Glyph::Bell,
        104 => Glyph::Screens,

        _ => return None,
    })
}

#[allow(clippy::too_many_lines)]
fn decode_screen(
    reader: &mut Reader<'_>,
    depth: usize,
    count: &mut usize,
    version: u8,
) -> Result<Screen, ProtocolError> {
    let id = reader.u32()?;
    let bar_flag = reader.u8()?;
    // 2 and 3 are 0 and 1 with the auto-hide bit set, and only protocol 15
    // and later may set it, so an older payload naming them is malformed
    // rather than quietly granted a hidden way out.
    let auto_hide_top_bar = match bar_flag {
        2 | 3 if version >= AUTO_HIDDEN_TOP_BAR_VERSION => true,
        2 | 3 => return Err(ProtocolError::InvalidValue("top bar flag")),
        _ => false,
    };
    let top_bar = match bar_flag {
        0 | 2 => None,
        1 | 3 => {
            let bar_id = NodeId(reader.u32()?);
            let title = reader.string()?;
            let count = usize::from(reader.u8()?);
            if count > MAX_BAR_ACTIONS {
                return Err(ProtocolError::InvalidValue("top bar action count"));
            }
            let mut actions = Vec::with_capacity(count);
            for _ in 0..count {
                actions.push(decode_bar_action(reader, version)?);
            }
            Some(TopBar {
                id: bar_id,
                title,
                actions,
            })
        }
        _ => return Err(ProtocolError::InvalidValue("top bar flag")),
    };
    let nav_bar = match reader.u8()? {
        0 => None,
        style @ 1..=3 => {
            let style = match style {
                1 => BarStyle::Navigation,
                2 => BarStyle::Actions,
                _ => {
                    if version < BROWSER_BAR_VERSION {
                        return Err(ProtocolError::InvalidValue("nav bar style"));
                    }
                    BarStyle::BrowserCompact
                }
            };
            let bar_id = NodeId(reader.u32()?);
            let len = usize::from(reader.u8()?);
            let selected = usize::from(reader.u8()?);
            let mut destinations = Vec::with_capacity(len);
            for _ in 0..len {
                destinations.push(decode_bar_action(reader, version)?);
            }
            if destinations.len() < MIN_NAV_DESTINATIONS {
                return Err(ProtocolError::InvalidValue("nav bar destinations"));
            }
            Some(NavBar {
                id: bar_id,
                // Clamped rather than rejected: an out of range selection is a
                // caller mistake, and refusing the frame would leave the reader
                // with no navigation at all. `None` is not a mistake, though,
                // so it is passed through rather than clamped onto the last
                // destination, which is what used to happen.
                selected: if selected == usize::from(NAV_SELECTION_NONE) {
                    None
                } else {
                    Some(min(selected, destinations.len() - 1))
                },
                destinations,
                style,
            })
        }
        _ => return Err(ProtocolError::InvalidValue("nav bar flag")),
    };
    let bottom_action = match reader.u8()? {
        0 => None,
        1 => Some(BottomAction::new(
            NodeId(reader.u32()?),
            decode_bar_action(reader, version)?,
        )),
        2 if version >= BOTTOM_PAIR_VERSION => {
            let id = NodeId(reader.u32()?);
            let first = decode_bar_action(reader, version)?;
            Some(BottomAction::new(id, first).with_beside(decode_bar_action(reader, version)?))
        }
        _ => return Err(ProtocolError::InvalidValue("bottom action flag")),
    };
    let page_turns = match reader.u8()? {
        0 => None,
        1 => Some(PageTurns::new(
            ActionId(reader.u32()?),
            ActionId(reader.u32()?),
        )),
        2 => Some(
            PageTurns::new(ActionId(reader.u32()?), ActionId(reader.u32()?))
                .with_menu(ActionId(reader.u32()?)),
        ),
        _ => return Err(ProtocolError::InvalidValue("page turn flag")),
    };
    let page_turns = match page_turns {
        None => None,
        Some(turns) => Some(match reader.u8()? {
            0 => turns,
            1 => turns.with_position(reader.u16()?, reader.u16()?),
            _ => return Err(ProtocolError::InvalidValue("page position flag")),
        }),
    };
    let gestures = reader.u8()?;
    if gestures > 7
        || (gestures & 2 != 0 && version < PINCH_VERSION)
        || (gestures & 4 != 0 && version < SWEEP_VERSION)
    {
        return Err(ProtocolError::InvalidValue("hold flag"));
    }
    let sweep = gestures & 4 != 0;
    let hold = if gestures & 1 != 0 {
        Some(ActionId(reader.u32()?))
    } else {
        None
    };
    let pinch = if gestures & 2 != 0 {
        let zoom_in = ActionId(reader.u32()?);
        let zoom_out = ActionId(reader.u32()?);
        if zoom_in.is_reserved() || zoom_out.is_reserved() {
            return Err(ProtocolError::InvalidValue("pinch actions"));
        }
        Some(kobo_ui::PinchActions { zoom_in, zoom_out })
    } else {
        None
    };
    // Zero is grey, and so is a colour this build has no name for, as it is
    // for a screen's accent: a wash is not worth refusing a page over.
    let sweep_tint = if sweep {
        kobo_ui::Accent::from_wire(reader.u8()?)
    } else {
        None
    };
    let owns_back = match reader.u8()? {
        0 => false,
        1 => true,
        _ => return Err(ProtocolError::InvalidValue("own back flag")),
    };
    let text_scale = match reader.u8()? {
        0 => None,
        value => {
            Some(TextScale::from_wire(value - 1).ok_or(ProtocolError::InvalidValue("text scale"))?)
        }
    };
    let (reading, book_margins) = match reader.u8()? {
        0 => (false, false),
        1 => (true, false),
        2 if version >= SWEEP_VERSION => (true, true),
        _ => return Err(ProtocolError::InvalidValue("reading flag")),
    };
    let reading_font = match reader.u8()? {
        0 => None,
        1 => Some(FontHandle(reader.u32()?)),
        _ => return Err(ProtocolError::InvalidValue("reading font flag")),
    };
    let count_nodes = usize::from(reader.u16()?);
    if count_nodes > MAX_NODES {
        return Err(ProtocolError::TooManyNodes);
    }
    let mut nodes = Vec::with_capacity(count_nodes);
    let mut runs = std::collections::BTreeMap::new();
    let mut book = std::collections::BTreeMap::new();
    for _ in 0..count_nodes {
        let node = decode_node(reader, depth, count, version)?;
        if version >= BOOK_TYPE_VERSION {
            if let Some(format) = book_type::decode(reader, &node)? {
                book.insert(node.id(), format);
            }
            if let Node::Heading { id, text, .. } = &node {
                let spans = decode_spans(reader, text, version)?;
                if !spans.is_empty() {
                    runs.insert(*id, spans);
                }
            }
        }
        nodes.push(node);
    }
    let overlay = match reader.u8()? {
        0 => None,
        1 => {
            let id = NodeId(reader.u32()?);
            let kind = match reader.u8()? {
                0 => kobo_ui::OverlayKind::Modal,
                1 => kobo_ui::OverlayKind::Popover {
                    anchor: ActionId(reader.u32()?),
                },
                2 if version >= FINE_TYPE_VERSION => {
                    let dismiss = ActionId(reader.u32()?);
                    if dismiss.is_reserved() {
                        return Err(ProtocolError::InvalidValue("dialogue dismissal"));
                    }
                    kobo_ui::OverlayKind::Dialog { dismiss }
                }
                _ => return Err(ProtocolError::InvalidValue("overlay kind")),
            };
            let title = reader.string()?;
            let count_overlay = usize::from(reader.u16()?);
            if count_overlay > MAX_NODES {
                return Err(ProtocolError::TooManyNodes);
            }
            let mut overlay_nodes = Vec::with_capacity(count_overlay);
            for _ in 0..count_overlay {
                overlay_nodes.push(decode_node(reader, depth, count, version)?);
            }
            Some(Box::new(kobo_ui::Overlay {
                id,
                kind,
                title,
                nodes: overlay_nodes,
            }))
        }
        _ => return Err(ProtocolError::InvalidValue("overlay flag")),
    };
    // Zero, and any value this build has no accent for, both read as none:
    // see [`ACCENT_VERSION`].
    let accent = if version >= ACCENT_VERSION {
        Accent::from_wire(reader.u8()?)
    } else {
        None
    };
    let mut screen = Screen::new(id, nodes);
    screen.runs = runs;
    screen.book = book;
    screen.overlay = overlay;
    screen.accent = kobo_ui::ScreenAccent::decided(accent);
    screen.top_bar = top_bar;
    screen.nav_bar = nav_bar;
    // Only when there is no bar. A frame carrying both is a peer that built
    // something this layer refuses to draw, and the bar is the one the content
    // above it was laid out against.
    if screen.nav_bar.is_none() {
        screen.bottom_action = bottom_action;
    }
    screen.page_turns = page_turns;
    screen.hold = hold;
    screen.sweep = sweep;
    screen.sweep_tint = sweep_tint;
    screen.pinch = pinch;
    screen.owns_back = owns_back;
    screen.text_scale = text_scale;
    screen.reading = reading;
    screen.book_margins = book_margins;
    screen.auto_hide_top_bar = auto_hide_top_bar;
    screen.reading_font = reading_font;
    screen.typography = if version < FOLIO_VERSION {
        kobo_ui::Typography::Paperback
    } else if version < QUIET_TYPE_VERSION {
        kobo_ui::Typography::Folio
    } else if version < FINE_TYPE_VERSION {
        kobo_ui::Typography::Quiet
    } else if version < BOOK_MARGIN_VERSION {
        kobo_ui::Typography::Fine
    } else {
        kobo_ui::Typography::Bound
    };
    Ok(screen)
}

// One exhaustive match over every node kind. Splitting it would only move
// arms out of reach of the compiler's exhaustiveness check, which is the one
// thing making it impossible to add a node and forget the wire format.
#[allow(clippy::too_many_lines)]
fn decode_node(
    reader: &mut Reader<'_>,
    depth: usize,
    count: &mut usize,
    version: u8,
) -> Result<Node, ProtocolError> {
    if depth > MAX_DEPTH {
        return Err(ProtocolError::TooDeep);
    }
    *count += 1;
    if *count > MAX_NODES {
        return Err(ProtocolError::TooManyNodes);
    }
    let tag = reader.u8()?;
    let id = NodeId(reader.u32()?);
    match tag {
        1 => Ok(Node::Heading {
            id,
            text: reader.string()?,
            level: reader.u8()?,
        }),
        2 => {
            let text = reader.string()?;
            let count = usize::from(reader.u8()?);
            let mut links = Vec::with_capacity(count.min(kobo_ui::MAX_TEXT_LINKS));
            for _ in 0..count {
                let action = ActionId(reader.u32()?);
                let start = reader.u32()? as usize;
                let end = reader.u32()? as usize;
                // Checked here rather than trusted, because these index a
                // string that came off the same wire and a bad pair would
                // panic the renderer rather than draw something wrong.
                if start < end
                    && end <= text.len()
                    && text.is_char_boundary(start)
                    && text.is_char_boundary(end)
                {
                    links.push(kobo_ui::TextLink { action, start, end });
                }
            }
            Ok(Node::Text { id, text, links })
        }
        28 => {
            let text = reader.string()?;
            let spans = decode_spans(reader, &text, version)?;
            let byte = reader.u8()?;
            let right_to_left = match byte & 12 {
                0 => None,
                4 if version >= BOOK_TYPE_VERSION => Some(false),
                8 if version >= BOOK_TYPE_VERSION => Some(true),
                _ => return Err(ProtocolError::InvalidValue("paragraph direction")),
            };
            let alignment = match byte & 3 {
                0 => kobo_ui::ParagraphAlignment::Start,
                1 => kobo_ui::ParagraphAlignment::Center,
                2 => kobo_ui::ParagraphAlignment::End,
                3 => kobo_ui::ParagraphAlignment::Justify,
                _ => return Err(ProtocolError::InvalidValue("paragraph alignment")),
            };
            let continues = version >= SWEEP_VERSION && byte & 0x40 != 0;
            let monospaced = version >= BOOK_TYPE_VERSION && byte & 0x80 != 0;
            let wrapping_byte = match version {
                BOOK_TYPE_VERSION.. => byte & 0x3f,
                SWEEP_VERSION.. => byte & 0xBF,
                _ => byte,
            };
            let wrapping = match (wrapping_byte >> 4, version >= SWEEP_VERSION) {
                (0, _) => kobo_ui::Wrapping::LineByLine,
                (1, true) => kobo_ui::Wrapping::WholeParagraph,
                (2, true) => kobo_ui::Wrapping::Hyphenated(kobo_ui::Hyphenation::UsEnglish),
                (3, true) => kobo_ui::Wrapping::Hyphenated(kobo_ui::Hyphenation::BritishEnglish),
                _ => return Err(ProtocolError::InvalidValue("paragraph alignment")),
            };
            let wrapping = if version >= BOOK_TYPE_VERSION {
                match (wrapping, reader.u8()?) {
                    (wrapping, 0) => wrapping,
                    (kobo_ui::Wrapping::WholeParagraph, 1) => {
                        kobo_ui::Wrapping::Hyphenated(kobo_ui::Hyphenation::French)
                    }
                    (kobo_ui::Wrapping::WholeParagraph, 2) => {
                        kobo_ui::Wrapping::Hyphenated(kobo_ui::Hyphenation::Spanish)
                    }
                    (kobo_ui::Wrapping::WholeParagraph, 3) => {
                        kobo_ui::Wrapping::Hyphenated(kobo_ui::Hyphenation::Italian)
                    }
                    (kobo_ui::Wrapping::WholeParagraph, 4) => {
                        kobo_ui::Wrapping::Hyphenated(kobo_ui::Hyphenation::Portuguese)
                    }
                    _ => return Err(ProtocolError::InvalidValue("paragraph dictionary")),
                }
            } else {
                wrapping
            };
            let presentation = kobo_ui::ParagraphPresentation {
                alignment,
                right_to_left,
                wrapping,
                continues,
                monospaced,
                line_height_percent: reader.u16()?.clamp(80, 250),
                margin_before_em: reader.u16()?.min(2_000),
                margin_after_em: reader.u16()?.min(2_000),
                first_line_indent_em: i16::from_ne_bytes(reader.u16()?.to_ne_bytes())
                    .clamp(-2_000, 2_000),
                ..kobo_ui::ParagraphPresentation::default()
            };
            let presentation = if version >= FINE_TYPE_VERSION {
                kobo_ui::ParagraphPresentation {
                    start_indent_em: reader.u16()?.min(2_000),
                    initial_lines: reader.u8()?.min(4),
                    ..presentation
                }
            } else {
                presentation
            };
            let link_count = usize::from(reader.u8()?);
            let mut links = Vec::with_capacity(link_count.min(kobo_ui::MAX_TEXT_LINKS));
            for _ in 0..link_count {
                let action = ActionId(reader.u32()?);
                let start = reader.u32()? as usize;
                let end = reader.u32()? as usize;
                if start < end
                    && end <= text.len()
                    && text.is_char_boundary(start)
                    && text.is_char_boundary(end)
                    && links.len() < kobo_ui::MAX_TEXT_LINKS
                {
                    links.push(kobo_ui::TextLink { action, start, end });
                }
            }
            let selection = match reader.u8()? {
                0 => None,
                1 => Some(kobo_ui::TextSelection {
                    context: reader.u64()?,
                    offset: reader.u32()?,
                }),
                _ => return Err(ProtocolError::InvalidValue("text selection flag")),
            };
            let formula_count = usize::from(reader.u8()?);
            let mut formulae = Vec::with_capacity(formula_count.min(kobo_ui::MAX_INLINE_FORMULAE));
            for _ in 0..formula_count {
                let handle = PictureHandle(reader.u32()?);
                let start = reader.u32()? as usize;
                let end = reader.u32()? as usize;
                let source = (reader.u32()?, reader.u32()?);
                // A formula that does not land on the text it stands in for
                // is dropped rather than drawn: the words are still there,
                // and a picture at the wrong offset would cover the wrong
                // ones. Formulas are kept in order and never overlapping so
                // that layout can walk them alongside the string.
                if start < end
                    && end <= text.len()
                    && text.is_char_boundary(start)
                    && text.is_char_boundary(end)
                    && formulae.len() < kobo_ui::MAX_INLINE_FORMULAE
                    && formulae
                        .last()
                        .is_none_or(|last: &kobo_ui::InlineFormula| last.end <= start)
                {
                    formulae.push(kobo_ui::InlineFormula {
                        start,
                        end,
                        handle,
                        source,
                    });
                }
            }
            Ok(Node::RichText {
                id,
                text,
                spans,
                links,
                presentation,
                selection,
                formulae,
            })
        }
        18 => {
            let depth = reader.u8()?;
            let role = reader.u8()?;
            // Anything other than the flag we write means no fold, on the same
            // principle as the role: a frame from a newer application should
            // still be readable as the comment it is.
            let fold = if reader.u8()? == 1 {
                Some(kobo_ui::Fold {
                    action: ActionId(reader.u32()?),
                    collapsed: reader.u8()? == 1,
                    hidden: reader.u16()?,
                })
            } else {
                None
            };
            Ok(Node::Quote {
                id,
                // Clamped rather than rejected: a depth past the cap is a
                // deeper reply, not a malformed frame, and the renderer was
                // always going to draw it at the cap anyway.
                depth: depth.min(kobo_ui::MAX_QUOTE_DEPTH),
                // An unknown role is prose. A frame from a newer application
                // that has invented a third kind of line should still be
                // readable, and the thing it certainly is not is a byline.
                role: match role {
                    1 => kobo_ui::QuoteRole::Byline,
                    2 if version >= QUIET_TYPE_VERSION => kobo_ui::QuoteRole::Command,
                    tag @ 3..=6 if version >= BOOK_TYPE_VERSION => {
                        kobo_ui::QuoteRole::Listing(match tag {
                            3 => kobo_ui::CodeSyntax::CStyle,
                            4 => kobo_ui::CodeSyntax::Script,
                            5 => kobo_ui::CodeSyntax::Sql,
                            _ => kobo_ui::CodeSyntax::Markup,
                        })
                    }
                    _ => kobo_ui::QuoteRole::Body,
                },
                fold,
                text: reader.string()?,
            })
        }
        3 => Ok(Node::Button {
            id,
            action: ActionId(reader.u32()?),
            state: match reader.u8()? {
                0 => ControlState::Enabled,
                1 => ControlState::Disabled,
                _ => return Err(ProtocolError::InvalidValue("control state")),
            },
            // An unrecognised emphasis is the quiet one. Guessing "primary"
            // for a value we do not understand would let a future application
            // fill every control on a screen by accident.
            emphasis: match reader.u8()? {
                1 => kobo_ui::Emphasis::Primary,
                2 => kobo_ui::Emphasis::Inline,
                3 => kobo_ui::Emphasis::CompactPrimary,
                4 => kobo_ui::Emphasis::Outlined,
                _ => kobo_ui::Emphasis::Normal,
            },
            label: reader.string()?,
        }),
        19 => Ok(Node::Secondary {
            id,
            text: reader.string()?,
        }),
        21 => {
            let title = reader.string()?;
            let value = if reader.u8()? == 0 {
                None
            } else {
                Some(reader.string()?)
            };
            let link = if version < FOLIO_VERSION {
                None
            } else {
                match reader.u8()? {
                    0 => None,
                    1 => {
                        let action = ActionId(reader.u32()?);
                        if action.is_reserved() {
                            return Err(ProtocolError::InvalidValue("reserved action id"));
                        }
                        Some(BarAction::new(action, reader.string()?))
                    }
                    _ => return Err(ProtocolError::InvalidValue("section link flag")),
                }
            };
            Ok(Node::Section {
                id,
                title,
                value,
                link,
            })
        }
        4 => {
            let child_count = usize::from(reader.u16()?);
            if child_count > MAX_NODES {
                return Err(ProtocolError::TooManyNodes);
            }
            let mut children = Vec::with_capacity(child_count);
            for _ in 0..child_count {
                children.push(decode_node(reader, depth + 1, count, version)?);
            }
            Ok(Node::Card { id, children })
        }
        24 => {
            let action = ActionId(reader.u32()?);
            if action.is_reserved() {
                return Err(ProtocolError::InvalidValue("reserved action id"));
            }
            let value = reader.string()?;
            let placeholder = reader.string()?;
            let clear = match reader.u8()? {
                0 => None,
                1 => {
                    let clear = ActionId(reader.u32()?);
                    if clear.is_reserved() {
                        return Err(ProtocolError::InvalidValue("reserved action id"));
                    }
                    Some(clear)
                }
                _ => return Err(ProtocolError::InvalidValue("field clear flag")),
            };
            let (kind, label, hint, error) = if version < CONTROLS_VERSION {
                (FieldKind::Text, None, None, None)
            } else {
                (
                    decode_field_kind(reader.u8()?)?,
                    reader.optional_string()?,
                    reader.optional_string()?,
                    reader.optional_string()?,
                )
            };
            Ok(Node::Field {
                id,
                action,
                value,
                placeholder,
                clear,
                label,
                hint,
                error,
                kind,
            })
        }
        25 => {
            let count_of_chips = usize::from(reader.u8()?);
            if count_of_chips > kobo_ui::MAX_CHIPS {
                return Err(ProtocolError::TooManyNodes);
            }
            let mut chips = Vec::with_capacity(count_of_chips);
            for _ in 0..count_of_chips {
                let action = ActionId(reader.u32()?);
                if action.is_reserved() {
                    return Err(ProtocolError::InvalidValue("reserved action id"));
                }
                let selected = match reader.u8()? {
                    0 => false,
                    1 => true,
                    _ => return Err(ProtocolError::InvalidValue("chip selected flag")),
                };
                chips.push(kobo_ui::Chip {
                    action,
                    label: reader.string()?,
                    selected,
                });
            }
            Ok(Node::Chips { id, chips })
        }
        26 => {
            let count_of_tabs = usize::from(reader.u8()?);
            if count_of_tabs > kobo_ui::MAX_TABS {
                return Err(ProtocolError::TooManyNodes);
            }
            let selected = usize::from(reader.u8()?);
            let mut tabs = Vec::with_capacity(count_of_tabs);
            for _ in 0..count_of_tabs {
                let action = ActionId(reader.u32()?);
                if action.is_reserved() {
                    return Err(ProtocolError::InvalidValue("reserved action id"));
                }
                tabs.push(kobo_ui::Chip {
                    action,
                    label: reader.string()?,
                    selected: false,
                });
            }
            let selected = if selected < tabs.len() { selected } else { 0 };
            Ok(Node::Tabs { id, tabs, selected })
        }
        23 => {
            let count_of_entries = usize::from(reader.u16()?);
            if count_of_entries > kobo_ui::MAX_FACTS {
                return Err(ProtocolError::TooManyNodes);
            }
            let mut entries = Vec::with_capacity(count_of_entries);
            for _ in 0..count_of_entries {
                entries.push((reader.string()?, reader.string()?));
            }
            Ok(Node::Facts { id, entries })
        }
        22 => {
            let align = match reader.u8()? {
                1 => kobo_ui::BandAlign::Middle,
                2 => kobo_ui::BandAlign::Bottom,
                _ => kobo_ui::BandAlign::Top,
            };
            let count_of_slots = usize::from(reader.u8()?);
            if count_of_slots > kobo_ui::MAX_BAND_SLOTS {
                return Err(ProtocolError::TooManyNodes);
            }
            let mut slots = Vec::with_capacity(count_of_slots);
            for _ in 0..count_of_slots {
                let width = match reader.u8()? {
                    0 => kobo_ui::SlotWidth::Natural,
                    2 => kobo_ui::SlotWidth::Fixed(reader.u16()?),
                    _ => kobo_ui::SlotWidth::Fill,
                };
                let inside = usize::from(reader.u16()?);
                if inside > MAX_NODES {
                    return Err(ProtocolError::TooManyNodes);
                }
                let mut nodes = Vec::with_capacity(inside);
                for _ in 0..inside {
                    nodes.push(decode_node(reader, depth + 1, count, version)?);
                }
                slots.push(kobo_ui::BandSlot::new(width, nodes));
            }
            Ok(Node::Band { id, align, slots })
        }
        5 => Ok(Node::Divider { id }),
        27 => Ok(Node::Flex { id }),
        6 => Ok(Node::Spacer {
            id,
            space: match reader.u8()? {
                0 => Space::Tight,
                1 => Space::Small,
                2 => Space::Medium,
                3 => Space::Large,
                _ => return Err(ProtocolError::InvalidValue("spacer scale")),
            },
        }),
        7 => Ok(Node::Progress {
            id,
            // Clamped rather than rejected, because a percentage over a
            // hundred is a caller mistake rather than a malformed frame.
            value: Percent::new(reader.u8()?),
        }),
        8 => {
            let page = reader.u16()?;
            let item_count = usize::from(reader.u16()?);
            if item_count > MAX_NODES {
                return Err(ProtocolError::TooManyNodes);
            }
            let mut items = Vec::with_capacity(item_count);
            for _ in 0..item_count {
                items.push(reader.string()?);
            }
            Ok(Node::PagedList { id, page, items })
        }
        9 => {
            let shape = match reader.u8()? {
                0 => TileShape::Square,
                1 => TileShape::Portrait,
                2 if version >= FOLIO_VERSION => TileShape::Card,
                _ => return Err(ProtocolError::InvalidValue("tile shape")),
            };
            let len = usize::from(reader.u8()?);
            let mut tiles = Vec::with_capacity(len);
            for _ in 0..len {
                let action = ActionId(reader.u32()?);
                if action.is_reserved() {
                    return Err(ProtocolError::InvalidValue("reserved action id"));
                }
                let label = reader.string()?;
                let glyph = glyph_at(reader.u8()?, version)
                    .ok_or(ProtocolError::InvalidValue("tile glyph"))?;
                let state = match reader.u8()? {
                    0 => TileState::Normal,
                    1 => TileState::Held,
                    2 => TileState::Unavailable,
                    3 => TileState::Busy,
                    _ => return Err(ProtocolError::InvalidValue("tile state")),
                };
                let badge = reader.string()?;
                let subtitle = reader.string()?;
                let value = if version < FOLIO_VERSION {
                    String::new()
                } else {
                    reader.string()?
                };
                let menu = if version < FOLIO_VERSION {
                    None
                } else {
                    match reader.u8()? {
                        0 => None,
                        1 => {
                            let action = ActionId(reader.u32()?);
                            if action.is_reserved() {
                                return Err(ProtocolError::InvalidValue("reserved action id"));
                            }
                            Some(action)
                        }
                        _ => return Err(ProtocolError::InvalidValue("tile menu flag")),
                    }
                };
                let picture = match reader.u8()? {
                    0 => None,
                    1 => Some(TilePicture {
                        handle: PictureHandle(reader.u32()?),
                        source: (reader.u32()?, reader.u32()?),
                    }),
                    _ => return Err(ProtocolError::InvalidValue("tile picture flag")),
                };
                tiles.push(Tile {
                    action,
                    menu,
                    label,
                    glyph,
                    picture,
                    state,
                    badge,
                    subtitle,
                    value,
                });
            }
            Ok(Node::TileGrid { id, tiles, shape })
        }
        31 if version >= FOLIO_VERSION => Ok(Node::PageRail {
            id,
            page: reader.u16()?,
            of: reader.u16()?,
        }),
        17 => {
            let handle = PictureHandle(reader.u32()?);
            let source = (reader.u32()?, reader.u32()?);
            let max_height_tenths_mm = reader.u16()?;
            let flags = reader.u8()?;
            if flags & !0b111 != 0
                || (flags & 4 != 0 && version < BROWSER_BAR_VERSION)
                || (flags & 0b10 != 0 && version < PICTURE_BLEED_VERSION)
            {
                return Err(ProtocolError::InvalidValue("picture flags"));
            }
            let mut links = Vec::new();
            if flags & 4 != 0 {
                let count = usize::from(reader.u8()?);
                if !(1..=kobo_ui::MAX_PICTURE_LINKS).contains(&count) {
                    return Err(ProtocolError::InvalidValue("picture link count"));
                }
                for _ in 0..count {
                    links.push(kobo_ui::PictureLink {
                        action: ActionId(reader.u32()?),
                        x: reader.u32()?,
                        y: reader.u32()?,
                        width: reader.u32()?,
                        height: reader.u32()?,
                    });
                }
                picture_link_bytes(&links, source, version)?;
            }
            Ok(Node::Picture {
                id,
                links,
                handle,
                source,
                max_height_tenths_mm,
                framed: flags & 0b1 != 0,
                bleed: flags & 0b10 != 0,
            })
        }
        10 => {
            let prompt = reader.string()?;
            let len = usize::from(reader.u8()?);
            let mut options = Vec::with_capacity(len);
            for _ in 0..len {
                options.push(decode_bar_action(reader, version)?);
            }
            // Clamped rather than refused: an answer that does not name one of
            // the options is a caller mistake, and refusing the frame would
            // cost the whole screen over a marker.
            let selected = match reader.u8()? {
                0 => None,
                marked if usize::from(marked) <= options.len() => Some(marked - 1),
                _ => None,
            };
            let freeform = match reader.u8()? {
                0 => None,
                1 => {
                    let action = ActionId(reader.u32()?);
                    if action.is_reserved() {
                        return Err(ProtocolError::InvalidValue("reserved action id"));
                    }
                    Some(Freeform {
                        action,
                        placeholder: reader.string()?,
                    })
                }
                _ => return Err(ProtocolError::InvalidValue("freeform flag")),
            };
            if options.is_empty() && freeform.is_none() {
                return Err(ProtocolError::InvalidValue("choice with no answers"));
            }
            Ok(Node::Choice {
                id,
                prompt,
                options,
                selected,
                freeform,
            })
        }
        30 => {
            let count = reader.u8()? as usize;
            let mut weights = Vec::with_capacity(count.min(MAX_NODES));
            for _ in 0..count {
                weights.push(reader.u16()?);
            }
            let count = reader.u8()? as usize;
            let mut rows = Vec::with_capacity(count.min(MAX_NODES));
            for _ in 0..count {
                let flags = reader.u8()?;
                if flags > 3 || (flags > 1 && version < BOOK_TYPE_VERSION) {
                    return Err(ProtocolError::InvalidValue("table heading flag"));
                }
                let count = reader.u8()?;
                let mut cells = Vec::with_capacity(usize::from(count));
                let mut spans = Vec::new();
                for _ in 0..count {
                    let cell = reader.string()?;
                    if flags & 2 != 0 {
                        spans.push(decode_spans(reader, &cell, version)?);
                    }
                    cells.push(cell);
                }
                rows.push(kobo_ui::TableRow {
                    header: flags & 1 != 0,
                    cells,
                    spans,
                });
            }
            Ok(Node::Table { id, rows, weights })
        }
        29 => {
            let label = reader.string()?;
            let less = decode_bar_action(reader, version)?;
            let more = decode_bar_action(reader, version)?;
            let mut states = [ControlState::Enabled; 2];
            for state in &mut states {
                *state = match reader.u8()? {
                    0 => ControlState::Enabled,
                    1 => ControlState::Disabled,
                    _ => return Err(ProtocolError::InvalidValue("stepper control state")),
                };
            }
            let [less_state, more_state] = states;
            let fill = match reader.u8()? {
                0 => None,
                marked if marked <= 101 => Some(marked - 1),
                _ => return Err(ProtocolError::InvalidValue("stepper fill")),
            };
            Ok(Node::Stepper {
                id,
                label,
                less,
                more,
                less_state,
                more_state,
                fill,
            })
        }
        11 => {
            let level = match reader.u8()? {
                0 => BannerLevel::Info,
                1 => BannerLevel::Attention,
                2 if version >= CONTROLS_VERSION => BannerLevel::Success,
                3 if version >= CONTROLS_VERSION => BannerLevel::Error,
                _ => return Err(ProtocolError::InvalidValue("banner level")),
            };
            let text = reader.string()?;
            let action = if version < CONTROLS_VERSION {
                None
            } else {
                match reader.u8()? {
                    0 => None,
                    1 => Some(decode_bar_action(reader, version)?),
                    _ => return Err(ProtocolError::InvalidValue("banner action flag")),
                }
            };
            Ok(Node::Banner {
                id,
                level,
                text,
                action,
            })
        }
        35 if version >= CONTROLS_VERSION => {
            let action = ActionId(reader.u32()?);
            if action.is_reserved() {
                return Err(ProtocolError::InvalidValue("reserved action id"));
            }
            let flags = reader.u8()?;
            if flags & !0b11 != 0 {
                return Err(ProtocolError::InvalidValue("toggle flags"));
            }
            Ok(Node::Toggle {
                id,
                action,
                on: flags & 0b1 != 0,
                state: if flags & 0b10 == 0 {
                    ControlState::Enabled
                } else {
                    ControlState::Disabled
                },
                label: reader.string()?,
                summary: reader.string()?,
            })
        }
        36 if version >= CONTROLS_VERSION => {
            let count = reader.u32()?;
            let shown = usize::from(reader.u8()?);
            if shown > kobo_ui::MAX_SELECTION_ACTIONS {
                return Err(ProtocolError::TooManyNodes);
            }
            let mut actions = Vec::with_capacity(shown);
            for _ in 0..shown {
                actions.push(decode_bar_action(reader, version)?);
            }
            Ok(Node::SelectionBar { id, count, actions })
        }
        37 if version >= CONTROLS_VERSION => {
            let prompt = reader.string()?;
            let count = usize::from(reader.u16()?);
            if count > kobo_ui::MAX_OPTIONS {
                return Err(ProtocolError::TooManyNodes);
            }
            let mut options = Vec::with_capacity(count);
            for _ in 0..count {
                let action = ActionId(reader.u32()?);
                if action.is_reserved() {
                    return Err(ProtocolError::InvalidValue("reserved action id"));
                }
                options.push(kobo_ui::OptionRow {
                    action,
                    label: reader.string()?,
                    summary: reader.string()?,
                });
            }
            // Clamped rather than refused, for the reason a choice gives.
            let selected = match reader.u16()? {
                0 => None,
                marked if usize::from(marked) <= options.len() => Some(marked - 1),
                _ => None,
            };
            let page = reader.u16()?;
            let previous = ActionId(reader.u32()?);
            let next = ActionId(reader.u32()?);
            if previous.is_reserved() || next.is_reserved() {
                return Err(ProtocolError::InvalidValue("reserved action id"));
            }
            Ok(Node::Options {
                id,
                prompt,
                options,
                selected,
                page,
                previous,
                next,
            })
        }
        38 if version >= CONTROLS_VERSION => {
            let payload = reader.string()?;
            if payload.len() > kobo_ui::MAX_CODE_BYTES {
                return Err(ProtocolError::InvalidValue("code payload"));
            }
            Ok(Node::Code {
                id,
                payload,
                caption: reader.string()?,
            })
        }
        39 if version >= CONTROLS_VERSION => {
            let current = reader.u8()?;
            let total = reader.u8()?;
            if total == 0 || usize::from(total) > kobo_ui::MAX_STEPS {
                return Err(ProtocolError::InvalidValue("step count"));
            }
            let named = usize::from(reader.u8()?);
            if named != 0 && named != usize::from(total) {
                return Err(ProtocolError::InvalidValue("step labels"));
            }
            let mut labels = Vec::with_capacity(named);
            for _ in 0..named {
                labels.push(reader.string()?);
            }
            Ok(Node::Steps {
                id,
                // Clamped rather than refused, as a tab's selection is.
                current: current.min(total - 1),
                total,
                labels,
            })
        }
        12 => Ok(Node::Skeleton {
            id,
            lines: reader.u8()?,
        }),
        20 => {
            let glyph = match reader.u8()? {
                0 => None,
                1 => Some(
                    glyph_at(reader.u8()?, version)
                        .ok_or(ProtocolError::InvalidValue("splash glyph"))?,
                ),
                _ => return Err(ProtocolError::InvalidValue("splash glyph flag")),
            };
            Ok(Node::Splash {
                id,
                glyph,
                title: reader.string()?,
                summary: reader.string()?,
            })
        }
        13 => {
            let label = reader.string()?;
            let progress = match reader.u8()? {
                0 => None,
                1 => Some(Percent::new(reader.u8()?)),
                _ => return Err(ProtocolError::InvalidValue("activity progress flag")),
            };
            let cancel = match reader.u8()? {
                0 => None,
                1 => Some(decode_bar_action(reader, version)?),
                _ => return Err(ProtocolError::InvalidValue("activity cancel flag")),
            };
            let transferred = match reader.u8()? {
                0 => None,
                1 => {
                    let received = reader.u64()?;
                    let total = match reader.u8()? {
                        0 => None,
                        1 => Some(reader.u64()?),
                        _ => return Err(ProtocolError::InvalidValue("activity total flag")),
                    };
                    Some((received, total))
                }
                _ => return Err(ProtocolError::InvalidValue("activity transfer flag")),
            };
            let failure = match reader.u8()? {
                0 => None,
                1 => {
                    let resumable = match reader.u8()? {
                        0 => false,
                        1 => true,
                        _ => return Err(ProtocolError::InvalidValue("activity resumable flag")),
                    };
                    Some(TransferFailure {
                        resumable,
                        reason: reader.string()?,
                    })
                }
                _ => return Err(ProtocolError::InvalidValue("activity failure flag")),
            };
            Ok(Node::Activity {
                id,
                label,
                progress,
                cancel,
                transferred,
                failure,
            })
        }
        16 => {
            let count = usize::from(reader.u8()?);
            if count > MAX_TERMINAL_ROWS {
                return Err(ProtocolError::TooManyNodes);
            }
            let mut rows = Vec::with_capacity(count);
            for _ in 0..count {
                let row = reader.string()?;
                if row.chars().count() > MAX_TERMINAL_COLUMNS {
                    return Err(ProtocolError::InvalidValue("terminal row too wide"));
                }
                rows.push(row);
            }
            let flag = reader.u8()?;
            let has_runs = version >= TERMINAL_STYLE_VERSION && flag & TERMINAL_STYLED != 0;
            let flag = if has_runs {
                flag & !TERMINAL_STYLED
            } else {
                flag
            };
            let look = match TerminalLook::from_wire(flag / 2) {
                Some(TerminalLook::Paper) => TerminalLook::Paper,
                Some(look) if version >= TERMINAL_LOOK_VERSION => look,
                _ => return Err(ProtocolError::InvalidValue("terminal cursor flag")),
            };
            let cursor = if flag % 2 == 1 {
                Some(Caret::new(reader.u16()?, reader.u16()?))
            } else {
                None
            };
            let mut styles = Vec::new();
            if has_runs {
                styles.reserve(rows.len());
                for _ in 0..rows.len() {
                    let count = usize::from(reader.u8()?);
                    if count > MAX_TERMINAL_RUNS {
                        return Err(ProtocolError::InvalidValue("terminal runs"));
                    }
                    let mut runs = Vec::with_capacity(count);
                    for _ in 0..count {
                        let start = reader.u16()?;
                        let length = reader.u16()?;
                        let foreground = read_terminal_colour(reader)?;
                        let background = read_terminal_colour(reader)?;
                        let flags = reader.u8()?;
                        if flags & !TerminalStyle::ALL_FLAGS != 0 {
                            return Err(ProtocolError::InvalidValue("terminal style flags"));
                        }
                        runs.push(TerminalRun {
                            start,
                            length,
                            style: TerminalStyle {
                                foreground,
                                background,
                                flags,
                            },
                        });
                    }
                    styles.push(runs);
                }
            }
            Ok(Node::Terminal {
                id,
                rows,
                cursor,
                look,
                styles,
            })
        }
        32 if version >= 14 => board::read(reader, id),
        34 if version >= 14 => pencil::read(reader, id, version),
        tag @ (15 | 33) if tag == 15 || version >= 14 => {
            let columns = reader.u8()?;
            if columns == 0 || columns > kobo_ui::MAX_COLUMNS {
                return Err(ProtocolError::InvalidValue("grid columns"));
            }
            let square = match reader.u8()? {
                0 => false,
                1 => true,
                _ => return Err(ProtocolError::InvalidValue("grid square flag")),
            };
            let len = usize::from(reader.u8()?);
            if len > kobo_ui::MAX_CELLS {
                return Err(ProtocolError::TooManyNodes);
            }
            let mut cells = Vec::with_capacity(len);
            for _ in 0..len {
                let action = ActionId(reader.u32()?);
                if action.is_reserved() {
                    return Err(ProtocolError::InvalidValue("reserved action id"));
                }
                let label = reader.string()?;
                let cell = Cell::new(action, label);
                let cell = match reader.u8()? {
                    0 => cell,
                    1 => cell.with_glyph(
                        glyph_at(reader.u8()?, version)
                            .ok_or(ProtocolError::InvalidValue("glyph"))?,
                    ),
                    _ => return Err(ProtocolError::InvalidValue("cell glyph flag")),
                };
                let mut cell = if version >= 13 {
                    let flags = reader.u8()?;
                    let tone = if version >= CELL_TONE_VERSION {
                        kobo_ui::CellTone::from_code(flags >> 1).filter(|tone| {
                            *tone != kobo_ui::CellTone::Struck || version >= STRUCK_MARK_VERSION
                        })
                    } else {
                        (flags >> 1 == 0).then_some(kobo_ui::CellTone::Plain)
                    }
                    .ok_or(ProtocolError::InvalidValue("cell selected flag"))?;
                    cell.with_selected(flags & 1 == 1).with_tone(tone)
                } else {
                    cell
                };
                if tag == 33 {
                    if !square {
                        return Err(ProtocolError::InvalidValue("numbered board must be square"));
                    }
                    cell.corner = match reader.u8()? {
                        0 => None,
                        n @ 1..=99 => Some(n),
                        _ => return Err(ProtocolError::InvalidValue("clue number")),
                    };
                }
                cells.push(cell);
            }
            Ok(Node::Grid {
                id,
                columns,
                square,
                cells,
            })
        }
        14 => {
            let len = usize::from(reader.u8()?);
            let mut rows = Vec::with_capacity(len);
            for _ in 0..len {
                let action = ActionId(reader.u32()?);
                if action.is_reserved() {
                    return Err(ProtocolError::InvalidValue("reserved action id"));
                }
                let title = reader.string()?;
                let summary = reader.string()?;
                let lead = read_row_lead(reader, version)?;
                let state = decode_row_state(reader.u8()?, version)
                    .ok_or(ProtocolError::InvalidValue("row state"))?;
                let trailing = if reader.u8()? == 0 {
                    None
                } else {
                    Some(reader.string()?)
                };
                let menu = if reader.u8()? == 0 {
                    None
                } else {
                    let menu = ActionId(reader.u32()?);
                    if menu.is_reserved() {
                        return Err(ProtocolError::InvalidValue("reserved action id"));
                    }
                    Some(menu)
                };
                let (button, badge) = if version < CONTROLS_VERSION {
                    (None, None)
                } else {
                    let button = match reader.u8()? {
                        0 => None,
                        1 => Some(decode_bar_action(reader, version)?),
                        _ => return Err(ProtocolError::InvalidValue("row button flag")),
                    };
                    let badge = match reader.u8()? {
                        0 => None,
                        1 => Some(reader.u32()?),
                        _ => return Err(ProtocolError::InvalidValue("row badge flag")),
                    };
                    (button, badge)
                };
                rows.push(Row {
                    action,
                    title,
                    summary,
                    lead,
                    state,
                    trailing,
                    menu,
                    button,
                    badge,
                });
            }
            Ok(Node::Rows { id, rows })
        }
        _ => Err(ProtocolError::InvalidValue("node tag")),
    }
}

/// A row's lead is always [`ROW_LEAD_LEN`] bytes: a tag, a sixteen-bit value,
/// and a picture payload that is written as zeroes when the lead is not one.
///
/// Fixed width rather than variable, because `encoded_screen_len` has to
/// predict the size of every screen before a byte is written, and a length
/// that depends on which variant a row happens to carry is exactly the kind of
/// arithmetic that has already produced one `debug_assert` panic in this file.
/// Thirteen wasted bytes per row is the price of keeping that prediction a
/// constant, and it is a price worth paying twice.
fn push_row_lead(output: &mut Vec<u8>, lead: RowLead, version: u8) {
    let before = output.len();
    match lead {
        RowLead::Icon(glyph) => {
            output.push(0);
            push_u16(output, u16::from(glyph_tag(glyph, version)));
        }
        RowLead::Number(number) => {
            output.push(1);
            push_u16(output, number);
        }
        RowLead::Picture(picture, glyph) => {
            output.push(2);
            push_u16(output, u16::from(glyph_tag(glyph, version)));
            push_u32(output, picture.handle.0);
            push_u32(output, picture.source.0);
            push_u32(output, picture.source.1);
        }
    }
    output.resize(before + ROW_LEAD_LEN, 0);
    debug_assert_eq!(output.len(), before + ROW_LEAD_LEN);
}

/// The fixed width of an encoded row lead.
const ROW_LEAD_LEN: usize = 15;

fn read_row_lead(reader: &mut Reader<'_>, version: u8) -> Result<RowLead, ProtocolError> {
    let tag = reader.u8()?;
    let value = reader.u16()?;
    let glyph = || {
        u8::try_from(value)
            .ok()
            .and_then(|tag| glyph_at(tag, version))
            .ok_or(ProtocolError::InvalidValue("row glyph"))
    };
    let lead = match tag {
        0 => RowLead::Icon(glyph()?),
        1 => RowLead::Number(value),
        2 => {
            let handle = PictureHandle(reader.u32()?);
            let source = (reader.u32()?, reader.u32()?);
            RowLead::Picture(TilePicture { handle, source }, glyph()?)
        }
        _ => return Err(ProtocolError::InvalidValue("row lead")),
    };
    // The padding the encoder wrote, so every lead costs the same however it
    // was built.
    let written = if tag == 2 { 15 } else { 3 };
    for _ in written..ROW_LEAD_LEN {
        reader.u8()?;
    }
    Ok(lead)
}

fn push_string(output: &mut Vec<u8>, text: &str) -> Result<(), ProtocolError> {
    if text.len() > MAX_STRING_LEN {
        return Err(ProtocolError::StringTooLarge);
    }
    push_u16(
        output,
        u16::try_from(text.len()).map_err(|_| ProtocolError::StringTooLarge)?,
    );
    output.extend_from_slice(text.as_bytes());
    Ok(())
}

/// Writes a request body, which is length-prefixed with four bytes rather than
/// two because a body is allowed to be far larger than a label.
fn push_long_string(output: &mut Vec<u8>, text: &str) -> Result<(), ProtocolError> {
    if text.len() > MAX_POST_BODY_LEN {
        return Err(ProtocolError::StringTooLarge);
    }
    push_u32(
        output,
        u32::try_from(text.len()).map_err(|_| ProtocolError::StringTooLarge)?,
    );
    output.extend_from_slice(text.as_bytes());
    Ok(())
}

fn push_u16(output: &mut Vec<u8>, value: u16) {
    output.extend_from_slice(&value.to_be_bytes());
}

fn push_u32(output: &mut Vec<u8>, value: u32) {
    output.extend_from_slice(&value.to_be_bytes());
}

/// A present flag then the value, which is how every optional field on the
/// wire is written. Three small helpers rather than one generic one, because
/// the alternative is a trait bound to read for the sake of nine call sites.
fn push_optional_u8(output: &mut Vec<u8>, value: Option<u8>) {
    output.push(u8::from(value.is_some()));
    output.push(value.unwrap_or(0));
}

fn push_optional_i32(output: &mut Vec<u8>, value: Option<i32>) {
    output.push(u8::from(value.is_some()));
    output.extend_from_slice(&value.unwrap_or(0).to_be_bytes());
}

fn push_optional_string(output: &mut Vec<u8>, text: Option<&str>) -> Result<(), ProtocolError> {
    match text {
        None => {
            output.push(0);
            Ok(())
        }
        Some(text) => {
            output.push(1);
            push_string(output, text)
        }
    }
}

fn push_u64(output: &mut Vec<u8>, value: u64) {
    output.extend_from_slice(&value.to_be_bytes());
}

/// What a present flag is called when it decodes to something other than 0 or 1.
const PRESENT: &str = "optional field flag";

struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    fn take(&mut self, length: usize) -> Result<&'a [u8], ProtocolError> {
        let end = self
            .offset
            .checked_add(length)
            .ok_or(ProtocolError::Truncated)?;
        let slice = self
            .bytes
            .get(self.offset..end)
            .ok_or(ProtocolError::Truncated)?;
        self.offset = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, ProtocolError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, ProtocolError> {
        let bytes = self.take(2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self) -> Result<u32, ProtocolError> {
        let bytes = self.take(4)?;
        Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn optional_u8(&mut self) -> Result<Option<u8>, ProtocolError> {
        let present = read_boolean(self, PRESENT)?;
        let value = self.u8()?;
        Ok(present.then_some(value))
    }

    fn optional_i32(&mut self) -> Result<Option<i32>, ProtocolError> {
        let present = read_boolean(self, PRESENT)?;
        let bytes = self.take(4)?;
        let value = i32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        Ok(present.then_some(value))
    }

    fn optional_string(&mut self) -> Result<Option<String>, ProtocolError> {
        if read_boolean(self, PRESENT)? {
            self.string().map(Some)
        } else {
            Ok(None)
        }
    }

    fn u64(&mut self) -> Result<u64, ProtocolError> {
        let bytes = self.take(8)?;
        let mut octets = [0u8; 8];
        octets.copy_from_slice(bytes);
        Ok(u64::from_be_bytes(octets))
    }

    fn string(&mut self) -> Result<String, ProtocolError> {
        let length = usize::from(self.u16()?);
        if length > MAX_STRING_LEN {
            return Err(ProtocolError::StringTooLarge);
        }
        let bytes = self.take(length)?;
        let text = std::str::from_utf8(bytes).map_err(|_| ProtocolError::InvalidUtf8)?;
        Ok(text.to_owned())
    }

    fn long_string(&mut self) -> Result<String, ProtocolError> {
        let length = usize::try_from(self.u32()?).map_err(|_| ProtocolError::StringTooLarge)?;
        if length > MAX_POST_BODY_LEN {
            return Err(ProtocolError::StringTooLarge);
        }
        let bytes = self.take(length)?;
        let text = std::str::from_utf8(bytes).map_err(|_| ProtocolError::InvalidUtf8)?;
        Ok(text.to_owned())
    }

    const fn is_finished(&self) -> bool {
        self.offset == self.bytes.len()
    }

    const fn remaining(&self) -> usize {
        self.bytes.len() - self.offset
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod node_coverage_tests;

#[cfg(test)]
mod controls_wire_tests;

#[cfg(test)]
mod store_tests;

fn encode_task_error(payload: &mut Vec<u8>, error: TaskError) {
    match error {
        TaskError::Denied => payload.push(0),
        TaskError::Unreachable => payload.push(1),
        TaskError::TooLarge => payload.push(2),
        TaskError::TimedOut => payload.push(3),
        TaskError::NotFound => payload.push(4),
        // Appended rather than inserted. The tags are the wire, and renumbering
        // them would make a new daemon and an older app disagree about what
        // went wrong without either of them noticing.
        TaskError::Offline => payload.push(5),
        TaskError::NoCredential => payload.push(6),
        TaskError::Unauthorized => payload.push(7),
        TaskError::RateLimited(seconds) => {
            payload.push(8);
            push_u32(payload, seconds);
        }
    }
}

fn encoded_task_error_len(error: TaskError) -> usize {
    if matches!(error, TaskError::RateLimited(_)) {
        5
    } else {
        1
    }
}

fn decode_task_error(reader: &mut Reader<'_>) -> Result<TaskError, ProtocolError> {
    Ok(match reader.u8()? {
        0 => TaskError::Denied,
        1 => TaskError::Unreachable,
        2 => TaskError::TooLarge,
        3 => TaskError::TimedOut,
        4 => TaskError::NotFound,
        5 => TaskError::Offline,
        6 => TaskError::NoCredential,
        7 => TaskError::Unauthorized,
        8 => TaskError::RateLimited(reader.u32()?),
        _ => return Err(ProtocolError::InvalidValue("task error")),
    })
}

#[cfg(test)]
mod task_error_tests;

#[cfg(test)]
mod picture_tests;

#[cfg(test)]
mod suspend_tests;

#[cfg(test)]
mod update_task_tests;

#[cfg(test)]
mod text_entry_tests;

#[cfg(test)]
mod library_range_tests;

#[cfg(test)]
mod accent_wire_tests;
#[cfg(test)]
mod answer_frame_tests;
#[cfg(test)]
mod bottom_pair_tests;
#[cfg(test)]
mod long_address_tests;
#[cfg(test)]
mod terminal_look_tests;

#[cfg(test)]
mod key_tests;
#[cfg(test)]
mod listing_tests;
#[cfg(test)]
mod sweep_wire_tests;
