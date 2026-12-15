use super::*;
use std::sync::atomic::{AtomicU32, Ordering};

fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let folder = std::env::temp_dir().join(format!(
        "kobo-print-store-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ignored = fs::remove_dir_all(&folder);
    folder
}

fn page(width: u32, height: u32, shade: u8) -> Page {
    Page {
        width,
        height,
        grey: vec![shade; usize::try_from(width * height).expect("a page")],
    }
}

#[test]
fn a_finished_document_opens_in_the_page_picture_reader_with_its_pages_in_order() {
    let folder = scratch("opens");
    let pile = Pile::new(&folder);
    let mut writing = pile.begin(1_765_800_000_000).expect("a document");
    for shade in [0, 128, 255] {
        assert_eq!(
            writing.add(&page(40, 60, shade)).expect("a page"),
            Added::Kept
        );
    }
    assert_eq!(writing.pages(), 3);
    let document = writing.finish("Boarding pass").expect("finished");
    assert_eq!(document.pages, 3);
    assert_eq!(document.title, "Boarding pass");
    assert_eq!(pile.documents(), [document.clone()]);

    let bytes = fs::read(folder.join(&document.file)).expect("the archive");
    let mut reader = kobo_comic::reader::Reader::open(bytes).expect("the reader opens it");
    for shade in [0_u8, 128, 255] {
        let picture = reader.render((40, 60)).expect("a page drawn");
        assert_eq!((picture.width(), picture.height()), (40, 60));
        assert!(
            picture
                .grey()
                .iter()
                .all(|pixel| pixel.abs_diff(shade) <= 8),
            "the page is not the shade that was printed"
        );
        reader.turn(true, (40, 60));
    }
    let _ignored = fs::remove_dir_all(&folder);
}

#[test]
fn a_document_given_up_half_way_leaves_nothing_behind() {
    let folder = scratch("abandoned");
    let pile = Pile::new(&folder);
    let mut writing = pile.begin(5).expect("a document");
    writing.add(&page(10, 10, 9)).expect("a page");
    drop(writing);
    assert!(pile.documents().is_empty());
    assert_eq!(fs::read_dir(&folder).expect("the folder").count(), 0);
    let _ignored = fs::remove_dir_all(&folder);
}

#[test]
fn a_document_with_no_pages_is_not_listed() {
    let folder = scratch("empty");
    let pile = Pile::new(&folder);
    let writing = pile.begin(5).expect("a document");
    assert!(writing.finish("Nothing").is_err());
    assert!(pile.documents().is_empty());
    assert_eq!(fs::read_dir(&folder).expect("the folder").count(), 0);
    let _ignored = fs::remove_dir_all(&folder);
}

#[test]
fn what_an_interrupted_print_left_is_swept_and_finished_documents_are_not() {
    let folder = scratch("swept");
    let pile = Pile::new(&folder);
    let mut writing = pile.begin(5).expect("a document");
    writing.add(&page(10, 10, 9)).expect("a page");
    let kept = writing.finish("Kept").expect("finished");
    fs::write(folder.join(".p000000000006-0.cbz.writing"), b"half").expect("a leftover");
    pile.sweep();
    let names: Vec<String> = fs::read_dir(&folder)
        .expect("the folder")
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names.contains(&kept.file));
    assert!(names.contains(&printed::INDEX.to_owned()));
    let _ignored = fs::remove_dir_all(&folder);
}

#[test]
fn the_newest_document_is_first_and_the_oldest_goes_when_the_pile_is_full() {
    let folder = scratch("full");
    let pile = Pile::new(&folder);
    let mut files = Vec::new();
    for arrived in 0..=u64::try_from(printed::MAX_DOCUMENTS).expect("a count") {
        let mut writing = pile.begin(arrived).expect("a document");
        writing.add(&page(4, 4, 200)).expect("a page");
        files.push(
            writing
                .finish(&format!("Document {arrived}"))
                .expect("finished")
                .file,
        );
    }
    let documents = pile.documents();
    assert_eq!(documents.len(), printed::MAX_DOCUMENTS);
    assert_eq!(documents[0].file, files[printed::MAX_DOCUMENTS]);
    assert!(
        !folder.join(&files[0]).exists(),
        "the oldest is still on the card"
    );
    assert!(folder.join(&files[1]).exists());
    let _ignored = fs::remove_dir_all(&folder);
}

#[test]
fn two_documents_that_arrive_in_the_same_moment_are_kept_apart() {
    let folder = scratch("same-moment");
    let pile = Pile::new(&folder);
    let mut first = pile.begin(77).expect("a document");
    first.add(&page(4, 4, 1)).expect("a page");
    let first = first.finish("One").expect("finished");
    let mut second = pile.begin(77).expect("a document");
    second.add(&page(4, 4, 2)).expect("a page");
    let second = second.finish("Two").expect("finished");
    assert_ne!(first.file, second.file);
    assert_eq!(pile.documents().len(), 2);
    let _ignored = fs::remove_dir_all(&folder);
}

#[test]
fn a_document_stops_taking_pages_at_the_most_it_may_hold() {
    let folder = scratch("long");
    let pile = Pile::new(&folder);
    let mut writing = pile.begin(5).expect("a document");
    let small = page(2, 2, 255);
    for _ in 0..MAX_PAGES {
        assert_eq!(writing.add(&small).expect("a page"), Added::Kept);
    }
    assert_eq!(writing.add(&small).expect("the page too many"), Added::Full);
    let document = writing.finish("Long").expect("finished");
    assert_eq!(usize::from(document.pages), MAX_PAGES);
    let _ignored = fs::remove_dir_all(&folder);
}

#[test]
fn a_nameless_document_is_given_the_plain_name() {
    let folder = scratch("nameless");
    let pile = Pile::new(&folder);
    let mut writing = pile.begin(5).expect("a document");
    writing.add(&page(4, 4, 1)).expect("a page");
    assert_eq!(
        writing.finish(" \t ").expect("finished").title,
        super::super::UNTITLED
    );
    let _ignored = fs::remove_dir_all(&folder);
}

#[test]
fn a_page_is_halved_until_its_picture_is_small_enough_to_open() {
    let half = halved(&Page {
        width: 4,
        height: 2,
        grey: vec![0, 100, 10, 20, 0, 100, 30, 40],
    });
    assert_eq!(
        half,
        Page {
            width: 2,
            height: 1,
            grey: vec![50, 25],
        }
    );
}

#[test]
fn the_sum_beside_each_page_is_the_one_archives_use() {
    assert_eq!(checksum(b""), 0);
    assert_eq!(checksum(b"123456789"), 0xcbf4_3926);
}

#[test]
fn a_file_printed_again_is_numbered_so_both_can_be_told_apart() {
    let folder = scratch("numbered");
    let pile = Pile::new(&folder);
    let mut titles = Vec::new();
    for at in 1..=3 {
        let mut writing = pile.begin(at).expect("a document");
        writing.add(&page(4, 4, 1)).expect("a page");
        titles.push(writing.finish("Recipe.pdf").expect("finished").title);
    }
    assert_eq!(titles, ["Recipe.pdf", "Recipe.pdf (1)", "Recipe.pdf (2)"]);
    let _ignored = fs::remove_dir_all(&folder);
}

#[test]
fn a_title_too_long_for_its_number_gives_up_its_end_and_keeps_the_number() {
    let folder = scratch("numbered-long");
    let pile = Pile::new(&folder);
    let long = "a".repeat(printed::MAX_TITLE_LEN);
    let mut titles = Vec::new();
    for at in 1..=2 {
        let mut writing = pile.begin(at).expect("a document");
        writing.add(&page(4, 4, 1)).expect("a page");
        titles.push(writing.finish(&long).expect("finished").title);
    }
    assert_eq!(titles[0], long);
    assert!(titles[1].ends_with(" (1)"), "{}", titles[1]);
    assert_eq!(titles[1].len(), printed::MAX_TITLE_LEN);
    let _ignored = fs::remove_dir_all(&folder);
}
