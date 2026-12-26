//! Answers longer than any other frame, and the way they are written and read
//! without being in memory twice.

use super::{
    encode, read_from, write_to, Frame, Header, Message, ProtocolError, StreamError, Task, TaskId,
    TaskOutcome, ACCEPTED_VERSIONS, HEADER_LEN, LARGE_ANSWER_HEADER, MAX_LARGE_ANSWER,
    MAX_TASK_BYTES, MAX_TASK_BYTES_U32, VERSION,
};

fn answer(version: u8, bytes: Vec<u8>) -> Frame {
    Frame {
        version,
        request_id: 7,
        message: Message::TaskOutcome {
            task: TaskId(3),
            outcome: TaskOutcome::Completed(bytes),
        },
    }
}

fn written(frame: &Frame) -> Vec<u8> {
    let mut out = Vec::new();
    write_to(&mut out, frame).expect("a frame");
    out
}

#[test]
fn an_answer_is_written_as_it_always_was_and_read_back_whole() {
    for version in ACCEPTED_VERSIONS {
        for bytes in [Vec::new(), b"a page".to_vec(), vec![5; 70_000]] {
            let frame = answer(version, bytes);
            let sent = written(&frame);
            assert_eq!(sent, encode(&frame).expect("a frame"));
            assert_eq!(read_from(&mut sent.as_slice()).expect("a frame"), frame);
        }
    }
}

#[test]
fn the_other_outcomes_are_read_as_before() {
    for outcome in [
        TaskOutcome::Cancelled,
        TaskOutcome::Failed(super::TaskError::NotFound),
        TaskOutcome::Failed(super::TaskError::RateLimited(90)),
    ] {
        let frame = Frame {
            version: VERSION,
            request_id: 1,
            message: Message::TaskOutcome {
                task: TaskId(9),
                outcome,
            },
        };
        assert_eq!(
            read_from(&mut written(&frame).as_slice()).expect("a frame"),
            frame
        );
    }
}

#[test]
fn a_script_of_ten_megabytes_arrives_and_one_past_the_limit_is_refused() {
    let frame = answer(VERSION, vec![b'x'; 10 * 1024 * 1024]);
    assert_eq!(
        read_from(&mut written(&frame).as_slice()).expect("a frame"),
        frame
    );
    let frame = answer(VERSION, vec![b'x'; MAX_LARGE_ANSWER as usize + 1]);
    assert!(matches!(
        write_to(&mut Vec::new(), &frame),
        Err(StreamError::Protocol(ProtocolError::FrameTooLarge))
    ));
    assert_eq!(encode(&frame), Err(ProtocolError::FrameTooLarge));
}

#[test]
fn a_length_that_disagrees_with_the_frame_or_ends_early_is_refused() {
    let sent = written(&answer(VERSION, b"a page".to_vec()));
    let mut wrong = sent.clone();
    wrong[HEADER_LEN + 8] += 1;
    assert!(read_from(&mut wrong.as_slice()).is_err());
    assert!(read_from(&mut &sent[..sent.len() - 1]).is_err());
}

#[test]
fn only_a_request_that_says_so_may_ask_for_more_than_an_older_application_can_take() {
    let arrives = |headers: Vec<Header>, wanted| {
        let frame = Frame {
            version: VERSION,
            request_id: 1,
            message: Message::Spawn {
                task: TaskId(1),
                work: Task::Fetch {
                    url: "https://example.org/program.js".into(),
                    offset: 0,
                    max_bytes: wanted,
                    credential: None,
                    headers,
                },
            },
        };
        match read_from(&mut written(&frame).as_slice()) {
            Ok(Frame {
                message:
                    Message::Spawn {
                        work: Task::Fetch { max_bytes, .. },
                        ..
                    },
                ..
            }) => max_bytes,
            other => panic!("not a fetch: {other:?}"),
        }
    };
    let says_so = || vec![Header::new("X-Cobalt-Large-Answer", "1")];
    assert!(says_so()[0].name.eq_ignore_ascii_case(LARGE_ANSWER_HEADER));
    assert_eq!(arrives(Vec::new(), u32::MAX), MAX_TASK_BYTES_U32);
    assert_eq!(arrives(Vec::new(), 100), 100);
    assert_eq!(arrives(says_so(), u32::MAX), MAX_LARGE_ANSWER);
    assert_eq!(arrives(says_so(), 9_000_000), 9_000_000);
    assert!(MAX_LARGE_ANSWER as usize > MAX_TASK_BYTES);
}
