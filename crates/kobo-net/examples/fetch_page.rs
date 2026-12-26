//! Fetches the files of a page the way the runtime does, and says how long it
//! took. A measurement and not a test: it needs the network.
//!
//! ```text
//! /usr/bin/time -l fetch_page FILE AT_ONCE PER_HOST [TIMES]
//! ```
//!
//! The first address in FILE is the page, which has to be there before
//! anything else is asked for. The rest follow, so many at once and no more
//! than so many from one host. Memory and processor time are for `time` to say.

use kobo_net::RequestOptions;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Instant;

fn fetch(url: &str) -> usize {
    let options = RequestOptions {
        report_address: true,
        whole: true,
        ..RequestOptions::default()
    };
    let accept = if url.contains(".css") || url.contains("only=styles") {
        "text/css,*/*;q=0.1"
    } else if [".jpg", ".png", ".JPG", "//i."]
        .iter()
        .any(|part| url.contains(part))
    {
        "image/png,image/jpeg;q=0.9"
    } else {
        "text/html,*/*;q=0.8"
    };
    let headers = [("Accept", accept)];
    let cancel = AtomicBool::new(false);
    match kobo_net::fetch_from_controlled(url, 0, 8 << 20, None, &headers, options, &cancel) {
        Ok(body) => body.len(),
        Err(error) => {
            println!("{error:?} for {url}");
            0
        }
    }
}

fn host(url: &str) -> String {
    url.split('/').nth(2).unwrap_or_default().to_owned()
}

struct Queue {
    waiting: VecDeque<String>,
    busy: HashMap<String, usize>,
}

fn page(urls: &[String], at_once: usize, per_host: usize) -> usize {
    let bytes = AtomicUsize::new(fetch(&urls[0]));
    let queue = Mutex::new(Queue {
        waiting: urls[1..].iter().cloned().collect(),
        busy: HashMap::new(),
    });
    let done = Condvar::new();
    std::thread::scope(|scope| {
        for _ in 0..at_once {
            scope.spawn(|| loop {
                let url = {
                    let mut queue = queue.lock().expect("the queue");
                    loop {
                        if queue.waiting.is_empty() {
                            return;
                        }
                        let free = queue.waiting.iter().position(|url| {
                            queue.busy.get(&host(url)).copied().unwrap_or(0) < per_host
                        });
                        if let Some(url) = free.and_then(|at| queue.waiting.remove(at)) {
                            *queue.busy.entry(host(&url)).or_default() += 1;
                            break url;
                        }
                        queue = done.wait(queue).expect("the queue");
                    }
                };
                bytes.fetch_add(fetch(&url), Ordering::SeqCst);
                let mut queue = queue.lock().expect("the queue");
                *queue.busy.entry(host(&url)).or_default() -= 1;
                drop(queue);
                done.notify_all();
            });
        }
    });
    bytes.into_inner()
}

fn main() {
    let mut given = std::env::args().skip(1);
    let file = given.next().expect("a file of addresses");
    let mut number = |otherwise| {
        given
            .next()
            .map_or(otherwise, |n| n.parse().expect("a number"))
    };
    let (at_once, per_host, times) = (number(11), number(6), number(1));
    let urls = std::fs::read_to_string(file).expect("the addresses");
    let urls: Vec<String> = urls.lines().map(str::to_owned).collect();
    for _ in 0..times {
        let began = Instant::now();
        let bytes = page(&urls, at_once, per_host);
        println!(
            "{} files, {bytes} bytes in {:?}",
            urls.len(),
            began.elapsed()
        );
    }
}
