use super::*;

/// One value as a sender writes it: its kind, its name and its bytes.
type Written<'a> = (u8, &'a str, &'a [u8]);

/// A request built by hand, the way a sender writes one.
fn request(operation: u16, groups: &[(u8, &[Written<'_>])]) -> Vec<u8> {
    let mut bytes = vec![2, 0];
    bytes.extend_from_slice(&operation.to_be_bytes());
    bytes.extend_from_slice(&7_u32.to_be_bytes());
    for (group, values) in groups {
        bytes.push(*group);
        for (tag, name, value) in *values {
            bytes.push(*tag);
            bytes.extend_from_slice(&u16::try_from(name.len()).expect("a name").to_be_bytes());
            bytes.extend_from_slice(name.as_bytes());
            bytes.extend_from_slice(&u16::try_from(value.len()).expect("a value").to_be_bytes());
            bytes.extend_from_slice(value);
        }
    }
    bytes.push(END);
    bytes
}

#[test]
fn a_request_is_read_up_to_its_end_mark_and_the_document_is_left_in_the_stream() {
    let mut bytes = request(
        operation::PRINT_JOB,
        &[(
            OPERATION,
            &[
                (TAG_CHARSET, "attributes-charset", b"utf-8"),
                (TAG_NAME, "job-name", b"Boarding pass"),
                (TAG_BOOLEAN, "last-document", &[1]),
                (TAG_INTEGER, "job-id", &12_i32.to_be_bytes()),
            ],
        )],
    );
    bytes.extend_from_slice(b"the document");
    let mut stream = bytes.as_slice();
    let request = Request::read(&mut stream).expect("a request");
    assert_eq!(request.version, (2, 0));
    assert_eq!(request.operation, operation::PRINT_JOB);
    assert_eq!(request.id, 7);
    assert_eq!(request.text("job-name").as_deref(), Some("Boarding pass"));
    assert_eq!(request.boolean("last-document"), Some(true));
    assert_eq!(request.integer("job-id"), Some(12));
    assert_eq!(request.text("document-format"), None);
    assert_eq!(stream, b"the document");
}

#[test]
fn an_attribute_with_several_values_keeps_them_all() {
    let bytes = request(
        operation::GET_PRINTER_ATTRIBUTES,
        &[(
            OPERATION,
            &[
                (TAG_KEYWORD, "requested-attributes", b"media-ready"),
                (TAG_KEYWORD, "", b"printer-state"),
            ],
        )],
    );
    let request = Request::read(&mut bytes.as_slice()).expect("a request");
    assert_eq!(
        request.texts("requested-attributes"),
        ["media-ready", "printer-state"]
    );
}

#[test]
fn a_value_of_the_wrong_kind_is_not_taken_for_a_number_or_a_yes() {
    let bytes = request(
        operation::SEND_DOCUMENT,
        &[(
            OPERATION,
            &[
                (TAG_KEYWORD, "job-id", b"12"),
                (TAG_INTEGER, "last-document", &1_i32.to_be_bytes()),
            ],
        )],
    );
    let request = Request::read(&mut bytes.as_slice()).expect("a request");
    assert_eq!(request.integer("job-id"), None);
    assert_eq!(request.boolean("last-document"), None);
}

#[test]
fn a_request_that_is_not_one_is_refused() {
    let mut value_first = vec![1, 1, 0, 2, 0, 0, 0, 1, TAG_KEYWORD];
    value_first.extend_from_slice(&[0, 1, b'a', 0, 1, b'b', END]);
    assert!(matches!(
        Request::read(&mut value_first.as_slice()),
        Err(Malformed::Shape(_))
    ));
    assert!(matches!(
        Request::read(&mut &[1_u8, 1, 0][..]),
        Err(Malformed::Stream(_))
    ));
    let endless = request(operation::PRINT_JOB, &[(OPERATION, &[])]);
    assert!(matches!(
        Request::read(&mut &endless[..endless.len() - 1]),
        Err(Malformed::Stream(_))
    ));
}

#[test]
fn a_request_with_more_attributes_than_one_may_carry_is_refused_without_reading_them_all() {
    let big = vec![b'x'; 60_000];
    let bytes = request(
        operation::PRINT_JOB,
        &[(
            OPERATION,
            &[
                (TAG_NAME, "job-name", &big),
                (TAG_NAME, "document-name", &big),
            ],
        )],
    );
    assert!(matches!(
        Request::read(&mut bytes.as_slice()),
        Err(Malformed::Shape(_))
    ));
}

#[test]
fn an_answer_reads_back_as_what_was_put_in_it() {
    let mut response = Response::new((2, 0), status::OK, 9);
    response.group(PRINTER);
    response.set("printer-state", &[Value::Enum(3)]);
    response.set(
        "document-format-supported",
        &[
            Value::Mime("image/pwg-raster".to_owned()),
            Value::Mime("image/urf".to_owned()),
        ],
    );
    response.set("nothing", &[]);
    let bytes = response.finish();
    assert_eq!(&bytes[..8], &[2, 0, 0, 0, 0, 0, 0, 9]);
    // An answer has the shape of a request, so the same reader reads it.
    let read = Request::read(&mut bytes.as_slice()).expect("an answer");
    assert_eq!(read.text("attributes-charset").as_deref(), Some("utf-8"));
    assert_eq!(
        read.text("attributes-natural-language").as_deref(),
        Some("en")
    );
    assert_eq!(read.integer("printer-state"), Some(3));
    assert_eq!(
        read.texts("document-format-supported"),
        ["image/pwg-raster", "image/urf"]
    );
    assert_eq!(read.text("nothing"), None);
}

#[test]
fn a_collection_is_written_as_its_members_between_two_marks() {
    let mut response = Response::new((1, 1), status::OK, 1);
    response.group(PRINTER);
    response.set(
        "media-size-supported",
        &[Value::Collection(vec![
            ("x-dimension".to_owned(), vec![Value::Integer(9077)]),
            ("y-dimension".to_owned(), vec![Value::Integer(12260)]),
        ])],
    );
    let bytes = response.finish();
    let mut expected = vec![TAG_COLLECTION, 0, 20];
    expected.extend_from_slice(b"media-size-supported");
    expected.extend_from_slice(&[0, 0]);
    expected.extend_from_slice(&[TAG_MEMBER_NAME, 0, 0, 0, 11]);
    expected.extend_from_slice(b"x-dimension");
    expected.extend_from_slice(&[TAG_INTEGER, 0, 0, 0, 4]);
    expected.extend_from_slice(&9077_i32.to_be_bytes());
    expected.extend_from_slice(&[TAG_MEMBER_NAME, 0, 0, 0, 11]);
    expected.extend_from_slice(b"y-dimension");
    expected.extend_from_slice(&[TAG_INTEGER, 0, 0, 0, 4]);
    expected.extend_from_slice(&12260_i32.to_be_bytes());
    expected.extend_from_slice(&[TAG_END_COLLECTION, 0, 0, 0, 0, END]);
    assert!(
        bytes.ends_with(&expected),
        "the collection is not written the way a sender reads one"
    );
}

#[test]
fn a_resolution_says_it_is_in_dots_per_inch_and_a_long_text_is_cut_to_fit() {
    let mut response = Response::new((1, 1), status::OK, 1);
    response.group(PRINTER);
    response.set("printer-resolution-default", &[Value::Resolution(300, 300)]);
    response.set("printer-info", &[Value::text(&"é".repeat(2000))]);
    let bytes = response.finish();
    let read = Request::read(&mut bytes.as_slice()).expect("an answer");
    let resolution = &read.attributes[2].values[0];
    assert_eq!(resolution.0, TAG_RESOLUTION);
    assert_eq!(resolution.1, [0, 0, 1, 44, 0, 0, 1, 44, 3]);
    let info = read.text("printer-info").expect("the text");
    assert_eq!(info.len(), 1022);
    assert!(info.chars().all(|c| c == 'é'));
}
