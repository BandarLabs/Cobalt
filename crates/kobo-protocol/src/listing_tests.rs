use super::{read_from, write_to, Frame, Message, StoreResult, MAX_LISTED_KEYS, VERSION};

/// A runtime closes an application it cannot send an answer to, so a listing
/// as long as the store may give has to go through.
#[test]
fn the_longest_listing_a_store_gives_can_be_sent_and_read() {
    let keys = (0..MAX_LISTED_KEYS).map(|n| format!("key-{n}")).collect();
    let frame = Frame {
        version: VERSION,
        request_id: 7,
        message: Message::StoreResult(StoreResult::Keys(keys)),
    };
    let mut sent = Vec::new();
    write_to(&mut sent, &frame).expect("sent");
    assert_eq!(read_from(&mut sent.as_slice()).expect("read"), frame);
}
