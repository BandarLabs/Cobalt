use super::{documents_word, Heard, State, PILE, TITLE, UNOPENED};
use crate::{Books, View, BACK, CANCEL_OPEN};
use kobo_sdk::prelude::*;
use kobo_sdk::printed::{self, Document};
use kobo_sdk::{StoreError, StoreRequest, StoreResult, CLARA_BW_METRICS, MAX_SHELF_CHUNK};
use kobo_ui::Chrome;
use std::collections::BTreeMap;

/// What the runtime's folder holds, by the names Books' shelf gives them.
type Folder = BTreeMap<String, Vec<u8>>;

fn checksum(bytes: &[u8]) -> u32 {
    let mut sum = u32::MAX;
    for &byte in bytes {
        sum ^= u32::from(byte);
        for _ in 0..8 {
            sum = if sum & 1 == 1 {
                (sum >> 1) ^ 0xedb8_8320
            } else {
                sum >> 1
            };
        }
    }
    !sum
}

/// An archive of `pages` small page pictures, stored without compression,
/// which is the form the runtime keeps a printed document in.
fn archive(pages: u16) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut directory = Vec::new();
    for page in 0..pages {
        let shade = u8::try_from(40 + page * 20).unwrap_or(u8::MAX);
        let picture = kobo_image::encode_png_grey(24, 32, &[shade; 24 * 32]).expect("a picture");
        let name = format!("{:04}.png", page + 1);
        let size = u32::try_from(picture.len()).expect("a small picture");
        let at = u32::try_from(bytes.len()).expect("a small archive");
        let mut described = Vec::new();
        // Version needed, flags, stored, time, date.
        described.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0x21, 0]);
        described.extend_from_slice(&checksum(&picture).to_le_bytes());
        described.extend_from_slice(&size.to_le_bytes());
        described.extend_from_slice(&size.to_le_bytes());
        described.extend_from_slice(&u16::try_from(name.len()).expect("short").to_le_bytes());
        described.extend_from_slice(&[0, 0]);
        bytes.extend_from_slice(b"PK\x03\x04");
        bytes.extend_from_slice(&described);
        bytes.extend_from_slice(name.as_bytes());
        bytes.extend_from_slice(&picture);
        directory.extend_from_slice(b"PK\x01\x02");
        directory.extend_from_slice(&[20, 0]);
        directory.extend_from_slice(&described);
        // Comment length, disk, internal and external attributes.
        directory.extend_from_slice(&[0; 10]);
        directory.extend_from_slice(&at.to_le_bytes());
        directory.extend_from_slice(name.as_bytes());
    }
    let start = u32::try_from(bytes.len()).expect("a small archive");
    let length = u32::try_from(directory.len()).expect("a small directory");
    bytes.extend_from_slice(&directory);
    bytes.extend_from_slice(b"PK\x05\x06");
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&pages.to_le_bytes());
    bytes.extend_from_slice(&pages.to_le_bytes());
    bytes.extend_from_slice(&length.to_le_bytes());
    bytes.extend_from_slice(&start.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    bytes
}

fn document(file: &str, title: &str, pages: u16) -> Document {
    Document {
        file: file.to_owned(),
        title: title.to_owned(),
        pages,
        printed_at: 1_797_000_000_000,
    }
}

/// The folder with these documents in it, each a real archive, and the
/// list that names them.
fn folder(documents: &[Document]) -> Folder {
    let mut folder = Folder::new();
    folder.insert(
        format!("{}{}", printed::WINDOW, printed::INDEX),
        printed::encode(documents),
    );
    for document in documents {
        folder.insert(document.shelf_name(), archive(document.pages));
    }
    folder
}

/// The shelf reads Books has asked for since the last look.
fn asked(context: &mut Context) -> Vec<(String, u32, u32)> {
    context
        .take_commands()
        .into_iter()
        .filter_map(|command| match command {
            Command::Store(StoreRequest::ShelfRead {
                name,
                offset,
                length,
            }) => Some((name, offset, length)),
            _ => None,
        })
        .collect()
}

/// Answers every shelf read from `folder` the way the runtime does, a
/// piece at a time, until Books asks for nothing more.
fn answer(books: &mut Books, context: &mut Context, folder: &Folder) {
    loop {
        let reads = asked(context);
        if reads.is_empty() {
            return;
        }
        for (name, offset, length) in reads {
            let result =
                folder
                    .get(&name)
                    .map_or(StoreResult::Denied(StoreError::Missing), |bytes| {
                        let from = usize::try_from(offset)
                            .unwrap_or(usize::MAX)
                            .min(bytes.len());
                        let to = from
                            .saturating_add(usize::try_from(length).unwrap_or(usize::MAX))
                            .min(bytes.len());
                        StoreResult::ShelfRead {
                            name: name.clone(),
                            offset,
                            bytes: bytes[from..to].to_vec(),
                            size: u32::try_from(bytes.len()).expect("a small file"),
                        }
                    });
            books.on_shelf(context, &name, result);
        }
    }
}

/// Books started on a reader whose printer folder holds `folder`.
fn started(folder: &Folder) -> (Books, Context) {
    let mut books = Books::seeded();
    let mut context = Context::default();
    books.on_start(&mut context);
    answer(&mut books, &mut context, folder);
    (books, context)
}

fn words(screen: &Screen) -> String {
    let layout = screen.layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true));
    layout
        .nodes
        .iter()
        .flat_map(|node| &node.text_lines)
        .cloned()
        .collect::<Vec<_>>()
        .join(" ")
}

fn pile_tile(screen: &Screen) -> Option<String> {
    screen.nodes.iter().find_map(|node| match node {
        Node::TileGrid { tiles, .. } => tiles
            .iter()
            .find(|tile| tile.action == action_id(PILE))
            .map(|tile| format!("{} / {}", tile.label, tile.subtitle)),
        _ => None,
    })
}

fn two() -> Vec<Document> {
    vec![
        document("p0000000000a2-0.cbz", "Boarding pass", 1),
        document("p0000000000a1-0.cbz", "Lease agreement", 3),
    ]
}

#[test]
fn the_pile_stands_on_home_only_once_something_has_been_printed() {
    let (mut books, mut context) = started(&Folder::new());
    assert_eq!(pile_tile(&books.home(&mut context)), None);

    // Pages printed while Books was in the background are there when it
    // comes forward again.
    books.on_foreground(&mut context);
    answer(&mut books, &mut context, &folder(&two()));
    assert_eq!(
        pile_tile(&books.home(&mut context)),
        Some(format!("{TITLE} / 2 documents"))
    );
    assert_eq!(documents_word(1), "1 document");
}

#[test]
fn a_reader_with_nothing_on_it_but_printed_pages_shows_the_pile_and_not_no_books() {
    let mut books = Books::empty();
    let mut context = Context::default();
    assert!(words(&books.home(&mut context)).contains("No books yet"));
    books.on_start(&mut context);
    answer(&mut books, &mut context, &folder(&two()));
    let home = books.home(&mut context);
    assert!(!words(&home).contains("No books yet"));
    assert!(pile_tile(&home).is_some());
}

#[test]
fn the_pile_lists_each_document_by_its_name_and_length_newest_first() {
    let (mut books, mut context) = started(&folder(&two()));
    books.on_action(&mut context, action_id(PILE));
    assert_eq!(books.view, View::Printed);
    let list = books
        .printed
        .list(&context, CANCEL_OPEN, "previous", "next");
    let said = words(&list);
    let first = said.find("Boarding pass").expect("the newer document");
    let second = said.find("Lease agreement").expect("the older document");
    assert!(first < second, "{said}");
    assert!(said.contains("1 page"), "{said}");
    assert!(said.contains("3 pages"), "{said}");
    assert!(
        !list
            .diagnostics(&CLARA_BW_METRICS, &Chrome::measuring(true))
            .has_errors(),
        "the list fits the panel"
    );
}

#[test]
fn a_document_opens_from_the_pile_turns_its_pages_and_closes_back_onto_the_pile() {
    let documents = two();
    let folder = folder(&documents);
    let (mut books, mut context) = started(&folder);
    books.on_action(&mut context, action_id(PILE));
    answer(&mut books, &mut context, &folder);

    books.on_action(&mut context, action_id("printed-1"));
    answer(&mut books, &mut context, &folder);
    assert_eq!(books.view, View::PrintedPage);
    let open = books.printed.open.as_ref().expect("an open document");
    assert_eq!(open.reader().comic().pages.len(), 3);
    assert_eq!(open.reader().memory().page, 0);

    // The reader's page buttons turn it, and stop at its last page.
    books.on_page_turn(&mut context, true);
    books.on_page_turn(&mut context, true);
    books.on_page_turn(&mut context, true);
    let open = books.printed.open.as_ref().expect("still open");
    assert_eq!(open.reader().memory().page, 2);

    books.on_action(&mut context, ActionId::BACK);
    assert_eq!(books.view, View::Printed);
    assert!(books.printed.open.is_none());
    books.on_action(&mut context, action_id(BACK));
    assert_eq!(books.view, View::Home);
}

#[test]
fn a_notice_that_pages_arrived_opens_that_document_even_over_an_open_book() {
    let documents = two();
    let folder = folder(&documents);
    let (mut books, mut context) = started(&Folder::new());
    // A book is open when the notice is tapped.
    books.on_action(&mut context, action_id("book-0"));
    let _ = context.take_commands();

    books.on_open_document(
        &mut context,
        format!("0/{}/{}", printed::FOLDER, documents[1].file),
    );
    answer(&mut books, &mut context, &folder);
    assert_eq!(books.view, View::PrintedPage);
    let open = books.printed.open.as_ref().expect("the document named");
    assert_eq!(open.reader().comic().pages.len(), 3);
    // Not taken for a library document, which it is not.
    assert_eq!(books.asked_to_open, None);

    // A second notice, tapped with the first document still open, puts
    // that one away and opens its own.
    books.on_open_document(
        &mut context,
        format!("0/{}/{}", printed::FOLDER, documents[0].file),
    );
    answer(&mut books, &mut context, &folder);
    assert_eq!(books.view, View::PrintedPage);
    let open = books.printed.open.as_ref().expect("the second document");
    assert_eq!(open.reader().comic().pages.len(), 1);
}

#[test]
fn a_notice_for_a_document_that_has_gone_shows_what_is_there_instead() {
    let folder = folder(&two());
    let (mut books, mut context) = started(&folder);
    books.on_open_document(
        &mut context,
        format!("0/{}/p0000000000ff-0.cbz", printed::FOLDER),
    );
    answer(&mut books, &mut context, &folder);
    assert_eq!(books.view, View::Home);
    assert!(books.printed.open.is_none());
    assert_eq!(books.printed.count(), 2);
}

#[test]
fn a_document_that_cannot_be_read_says_so_over_the_list_until_another_is_tapped() {
    let documents = two();
    let mut folder = folder(&documents);
    // Listed, and its file is not one the page reader can open.
    folder.insert(documents[0].shelf_name(), b"not an archive".to_vec());
    let (mut books, mut context) = started(&folder);
    books.on_action(&mut context, action_id(PILE));
    answer(&mut books, &mut context, &folder);

    books.on_action(&mut context, action_id("printed-0"));
    answer(&mut books, &mut context, &folder);
    assert_eq!(books.view, View::Printed);
    let list = books
        .printed
        .list(&context, CANCEL_OPEN, "previous", "next");
    assert!(words(&list).contains(UNOPENED));

    // And so does one whose file has gone from the folder.
    folder.remove(&documents[1].shelf_name());
    books.on_action(&mut context, action_id("printed-1"));
    assert!(!words(
        &books
            .printed
            .list(&context, CANCEL_OPEN, "previous", "next")
    )
    .contains(UNOPENED));
    answer(&mut books, &mut context, &folder);
    assert_eq!(books.view, View::Printed);
    assert!(words(
        &books
            .printed
            .list(&context, CANCEL_OPEN, "previous", "next")
    )
    .contains(UNOPENED));
}

#[test]
fn a_read_that_was_given_up_is_not_taken_for_the_start_of_the_next() {
    let documents = two();
    let folder = folder(&documents);
    let whole = folder[&documents[1].shelf_name()].clone();
    let size = u32::try_from(whole.len()).expect("a small file");
    let mut state = State {
        documents: documents.clone(),
        ..State::default()
    };
    let mut context = Context::default();

    state.open_row(&mut context, 1);
    assert!(state.arriving());
    assert_eq!(asked(&mut context).len(), 1);
    state.give_up();
    assert!(!state.arriving());

    // Tapped again before the first read was answered.
    state.open_row(&mut context, 1);
    assert_eq!(asked(&mut context).len(), 1);
    let name = documents[1].shelf_name();
    let piece = |bytes: &[u8]| StoreResult::ShelfRead {
        name: name.clone(),
        offset: 0,
        bytes: bytes.to_vec(),
        size,
    };
    // The answer to the read given up, then the answer to the one waited
    // for. The first is passed over; the second opens the document.
    assert_eq!(
        state.on_shelf(&mut context, &name, &piece(&whole)),
        Heard::Quiet
    );
    assert!(state.arriving());
    assert_eq!(
        state.on_shelf(&mut context, &name, &piece(&whole)),
        Heard::Opened
    );
    assert!(state.open.is_some());
}

#[test]
fn a_document_of_several_pieces_shows_how_much_has_arrived_and_can_be_cancelled() {
    let documents = two();
    let mut state = State {
        documents: documents.clone(),
        ..State::default()
    };
    let mut context = Context::default();
    state.open_row(&mut context, 0);
    let name = documents[0].shelf_name();
    let size = u32::try_from(MAX_SHELF_CHUNK * 3).expect("three pieces");
    let first = StoreResult::ShelfRead {
        name: name.clone(),
        offset: 0,
        bytes: vec![0; MAX_SHELF_CHUNK],
        size,
    };
    assert_eq!(state.on_shelf(&mut context, &name, &first), Heard::Moved);
    let screen = state.list(&context, CANCEL_OPEN, "previous", "next");
    let said = words(&screen);
    assert!(said.contains("Boarding pass"), "{said}");
    assert!(said.contains("Opening"), "{said}");
    assert!(said.contains("Cancel"), "{said}");

    state.give_up();
    let said = words(&state.list(&context, CANCEL_OPEN, "previous", "next"));
    assert!(said.contains("Lease agreement"), "{said}");
    assert!(!said.contains("Opening"), "{said}");
}

#[test]
fn a_list_that_cannot_be_read_is_an_empty_pile_and_other_shelf_names_are_left_alone() {
    let mut state = State {
        documents: two(),
        ..State::default()
    };
    let mut context = Context::default();
    assert_eq!(
        state.on_shelf(
            &mut context,
            "notes.txt",
            &StoreResult::Denied(StoreError::Missing)
        ),
        Heard::Elsewhere
    );
    state.refresh(&mut context);
    // One read at a time.
    state.refresh(&mut context);
    assert_eq!(asked(&mut context).len(), 1);
    assert_eq!(
        state.on_shelf(
            &mut context,
            "printed.index",
            &StoreResult::Denied(StoreError::Missing)
        ),
        Heard::Listed
    );
    assert_eq!(state.count(), 0);

    // Read again and still empty: nothing changed, so nothing is redrawn.
    state.refresh(&mut context);
    assert_eq!(
        state.on_shelf(
            &mut context,
            "printed.index",
            &StoreResult::Denied(StoreError::Missing)
        ),
        Heard::Quiet
    );
}
