//! Addresses longer than a label, which some sites give their scripts.

use super::{
    decode, encode, AudioSource, DeviceRequest, Frame, Message, Task, TaskId, UpdateMethod,
    ACCEPTED_VERSIONS, MAX_TASK_URL_LEN, MAX_URL_LEN, UPDATE_TASK_VERSION, VERSION,
};

fn address(length: usize) -> String {
    let start = "https://example.org/";
    format!("{start}{}", "a".repeat(length - start.len()))
}

/// A task of each kind that goes to an address.
fn tasks(length: usize) -> [Task; 3] {
    let (url, body, content_type) = (address(length), String::new(), "text/plain".to_owned());
    [
        Task::Fetch {
            url: url.clone(),
            offset: 0,
            max_bytes: 100,
            credential: None,
            headers: Vec::new(),
        },
        Task::Post {
            url: url.clone(),
            body: body.clone(),
            content_type: content_type.clone(),
            credential: None,
            headers: Vec::new(),
            max_bytes: 100,
        },
        Task::Update {
            method: UpdateMethod::Put,
            url,
            body,
            content_type,
            credential: None,
            headers: Vec::new(),
            max_bytes: 100,
        },
    ]
}

fn spawn(version: u8, work: Task) -> Frame {
    Frame {
        version,
        request_id: 1,
        message: Message::Spawn {
            task: TaskId(1),
            work,
        },
    }
}

#[test]
fn a_task_reaches_the_runtime_with_the_longest_address_and_not_with_one_past_it() {
    for version in ACCEPTED_VERSIONS {
        for work in tasks(MAX_TASK_URL_LEN) {
            if version < UPDATE_TASK_VERSION && matches!(work, Task::Update { .. }) {
                continue;
            }
            assert!(work.is_sendable());
            let frame = spawn(version, work);
            assert_eq!(decode(&encode(&frame).unwrap()).unwrap(), frame);
        }
    }
    for work in tasks(MAX_TASK_URL_LEN + 1) {
        assert!(!work.is_sendable());
        assert!(encode(&spawn(VERSION, work)).is_err());
    }
}

#[test]
fn a_stream_and_an_update_keep_to_the_shorter_address() {
    let requests = |length| {
        [
            DeviceRequest::LoadAudio {
                source: AudioSource::Stream(address(length)),
            },
            DeviceRequest::Update {
                url: address(length),
                sha256: "0".repeat(64),
            },
        ]
        .map(|request| {
            encode(&Frame {
                version: VERSION,
                request_id: 1,
                message: Message::DeviceRequest(request),
            })
        })
    };
    assert!(requests(MAX_URL_LEN).iter().all(Result::is_ok));
    assert!(requests(MAX_URL_LEN + 1).iter().all(Result::is_err));
}
