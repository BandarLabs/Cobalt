use super::*;

const ROOMY: Limits = Limits {
    sent_width: 10_000,
    sent_height: 15_000,
    kept_pixels: 1_000_000,
};

/// A page header in the standard format, with only the fields that are read.
fn standard_header(width: u32, height: u32, space: u32, bits: u32) -> Vec<u8> {
    let mut header = vec![0_u8; STANDARD_HEADER];
    let mut put = |at: usize, value: u32| header[at..at + 4].copy_from_slice(&value.to_be_bytes());
    put(372, width);
    put(376, height);
    put(384, 8);
    put(388, bits);
    put(392, width * bits / 8);
    put(400, space);
    header
}

fn other_header(width: u32, height: u32, bits: u8, space: u8) -> Vec<u8> {
    let mut header = vec![0_u8; OTHER_HEADER];
    header[0] = bits;
    header[1] = space;
    header[12..16].copy_from_slice(&width.to_be_bytes());
    header[16..20].copy_from_slice(&height.to_be_bytes());
    header
}

/// Rows written the plainest way the compression allows: each row once,
/// each pixel as it is.
fn plain_rows(rows: &[Vec<u8>], unit: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    for row in rows {
        bytes.push(0);
        for run in row.chunks(unit * 100) {
            let pixels = run.len() / unit;
            if pixels == 1 {
                bytes.push(0);
            } else {
                bytes.push(u8::try_from(257 - pixels).expect("a short run"));
            }
            bytes.extend_from_slice(run);
        }
    }
    bytes
}

fn standard_document(pages: &[Vec<u8>]) -> Vec<u8> {
    let mut document = STANDARD_MARK.to_vec();
    for page in pages {
        document.extend_from_slice(page);
    }
    document
}

fn pages_of(document: &[u8], limits: Limits) -> Result<Vec<Page>, Fault> {
    let mut pages = Pages::open(document, limits)?;
    let mut read = Vec::new();
    while let Some(page) = pages.next_page()? {
        read.push(page);
    }
    Ok(read)
}

#[test]
fn a_grey_page_in_the_standard_format_is_read_as_it_was_sent() {
    let rows = vec![vec![0, 64, 128], vec![255, 200, 10]];
    let mut page = standard_header(3, 2, SPACE_GREY, 8);
    page.extend(plain_rows(&rows, 1));
    let pages = pages_of(&standard_document(&[page]), ROOMY).expect("a page");
    assert_eq!(
        pages,
        [Page {
            width: 3,
            height: 2,
            grey: vec![0, 64, 128, 255, 200, 10],
        }]
    );
}

#[test]
fn a_run_repeats_its_pixel_and_a_row_repeats_itself() {
    let mut page = standard_header(4, 3, SPACE_GREY, 8);
    // One row, said to stand for three: a run of three sevens, then a nine.
    page.extend_from_slice(&[2, 2, 7, 0, 9]);
    let pages = pages_of(&standard_document(&[page]), ROOMY).expect("a page");
    assert_eq!(pages[0].grey, [7, 7, 7, 9].repeat(3));
}

#[test]
fn a_colour_page_is_kept_grey() {
    let mut page = standard_header(2, 1, SPACE_RGB, 24);
    page.extend(plain_rows(&[vec![255, 255, 255, 0, 0, 0]], 3));
    let pages = pages_of(&standard_document(&[page]), ROOMY).expect("a page");
    assert_eq!(pages[0].grey, [255, 0]);
}

#[test]
fn every_page_of_a_document_is_read_in_order() {
    let mut first = standard_header(1, 1, SPACE_GREY, 8);
    first.extend_from_slice(&[0, 0, 11]);
    let mut second = standard_header(2, 1, SPACE_GREY, 8);
    second.extend_from_slice(&[0, 1, 22]);
    let pages = pages_of(&standard_document(&[first, second]), ROOMY).expect("pages");
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0].grey, [11]);
    assert_eq!(pages[1].grey, [22, 22]);
}

#[test]
fn the_other_format_is_read_and_ends_after_the_pages_it_promised() {
    let mut document = OTHER_MARK.to_vec();
    document.extend_from_slice(&1_u32.to_be_bytes());
    document.extend(other_header(3, 2, 8, 0));
    // A row of one dark pixel and the rest left white, then a plain row.
    document.extend_from_slice(&[0, 0, 5, 128]);
    document.extend_from_slice(&[0, 0xfe, 1, 2, 3]);
    // What follows the promised page is not a page and is not read.
    document.extend_from_slice(b"not a page");
    let mut pages = Pages::open(document.as_slice(), ROOMY).expect("a document");
    assert_eq!(pages.format(), Format::Other);
    let page = pages.next_page().expect("a page").expect("the page");
    assert_eq!(page.grey, [5, 255, 255, 1, 2, 3]);
    assert!(pages.next_page().expect("the end").is_none());
}

#[test]
fn the_run_that_fills_a_row_with_white_is_refused_where_the_format_has_none() {
    let mut page = standard_header(3, 1, SPACE_GREY, 8);
    page.extend_from_slice(&[0, 128]);
    assert!(matches!(
        pages_of(&standard_document(&[page]), ROOMY),
        Err(Fault::Format(_))
    ));
}

#[test]
fn a_page_larger_than_is_kept_is_averaged_down_by_a_whole_number() {
    let limits = Limits {
        kept_pixels: 4,
        ..ROOMY
    };
    let rows = vec![
        vec![0, 0, 100, 100],
        vec![0, 0, 100, 100],
        vec![200, 200, 255, 255],
        vec![200, 200, 255, 255],
    ];
    let mut page = standard_header(4, 4, SPACE_GREY, 8);
    page.extend(plain_rows(&rows, 1));
    let pages = pages_of(&standard_document(&[page]), limits).expect("a page");
    assert_eq!(
        pages,
        [Page {
            width: 2,
            height: 2,
            grey: vec![0, 100, 200, 255],
        }]
    );
}

#[test]
fn a_page_sent_at_office_paper_size_is_kept_no_larger_than_the_limit() {
    // A sheet of office paper at the resolution asked for, all white, sent
    // as one row that repeats. Kept at four panels' worth of pixels.
    let limits = Limits {
        kept_pixels: 4 * 1072 * 1448,
        ..ROOMY
    };
    let (width, height) = (2480_u32, 3508_u32);
    let mut page = standard_header(width, height, SPACE_GREY, 8);
    let mut left = height;
    while left > 0 {
        let copies = left.min(256);
        page.push(u8::try_from(copies - 1).expect("a repeat"));
        let mut pixels = width;
        while pixels > 0 {
            let run = pixels.min(128);
            page.extend_from_slice(&[u8::try_from(run - 1).expect("a run"), 255]);
            pixels -= run;
        }
        left -= copies;
    }
    let pages = pages_of(&standard_document(&[page]), limits).expect("a page");
    assert_eq!((pages[0].width, pages[0].height), (1240, 1754));
    assert!(pages[0].grey.iter().all(|pixel| *pixel == 255));
}

#[test]
fn a_page_that_claims_an_enormous_size_is_refused_before_a_row_is_read() {
    let page = standard_header(60_000, 60_000, SPACE_GREY, 8);
    assert!(matches!(
        pages_of(&standard_document(&[page]), ROOMY),
        Err(Fault::Format(_))
    ));
    let empty = standard_header(0, 10, SPACE_GREY, 8);
    assert!(matches!(
        pages_of(&standard_document(&[empty]), ROOMY),
        Err(Fault::Format(_))
    ));
}

#[test]
fn a_run_that_overshoots_its_row_is_refused() {
    let mut page = standard_header(2, 1, SPACE_GREY, 8);
    page.extend_from_slice(&[0, 5, 1]);
    assert!(matches!(
        pages_of(&standard_document(&[page]), ROOMY),
        Err(Fault::Format(_))
    ));
}

#[test]
fn a_page_in_a_kind_of_colour_the_reader_does_not_take_is_refused() {
    // Four inks, which is what a page meant for a press is sent in.
    let mut page = standard_header(1, 1, 6, 32);
    page.extend_from_slice(&[0, 0, 1, 2, 3, 4]);
    assert!(matches!(
        pages_of(&standard_document(&[page]), ROOMY),
        Err(Fault::Format(_))
    ));
}

#[test]
fn a_document_that_stops_in_the_middle_of_a_page_is_a_failed_stream() {
    let mut page = standard_header(3, 2, SPACE_GREY, 8);
    page.extend_from_slice(&[0, 2, 9]);
    assert!(matches!(
        pages_of(&standard_document(&[page]), ROOMY),
        Err(Fault::Stream(_))
    ));
}

#[test]
fn bytes_that_are_neither_format_are_refused() {
    assert!(matches!(
        Pages::open(&b"%PDF-1.7 and so on"[..], ROOMY),
        Err(Fault::Format(_))
    ));
}
