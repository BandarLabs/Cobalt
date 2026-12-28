//! Shows web pages for the window of Smalt on the Mac.
//!
//! ```text
//! browse-engine broker     started by the window: keeps cookies, decides what
//!                          a page may ask for, and starts those below
//! browse-engine net        talks to servers; can open nothing but connections
//! browse-engine page       runs one page; can open neither files nor
//!                          connections and starts no other program
//! browse-engine gpu        draws the WebGL of one page; reaches the graphics
//!                          processor and neither files of anybody nor servers
//! ```
//!
//! What comes from the web is read in the last three only, and the system holds
//! them to that even if a page takes one of them over.

mod broker;
mod emoji;
mod fetch;
#[path = "../../../../apps/browser/src/fresh.rs"]
mod fresh;
mod gpu;
mod hand;
mod haste;
/// What [`fresh`] keeps.
mod jar {
    #[derive(Clone)]
    pub(crate) struct Answer {
        pub(crate) status: u16,
        pub(crate) url: String,
        pub(crate) headers: Vec<(String, String)>,
        pub(crate) body: Vec<u8>,
    }
}
mod ico;
mod kept;
#[path = "../../../../apps/browser/src/left_out.rs"]
#[allow(dead_code)]
mod left_out;
mod lines;
mod logins;
mod names;
mod page;
#[path = "../../../../tools/page-check/src/pictures.rs"]
mod pictures;
mod reader;
#[cfg(test)]
mod walls;
mod wire;
#[path = "../../../../tools/page-check/src/words.rs"]
#[allow(dead_code)]
mod words;

/// The form that sites know, with Smalt at its end. Forums send a browser they
/// have never heard of a page for search engines, and others send it scripts for
/// browsers of ten years ago.
pub const AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 \
     (KHTML, like Gecko) Chrome/159.0.0.0 Safari/537.36 Smalt/0.1";

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("broker") => broker::run(),
        Some("net") => fetch::run(),
        Some("page") => page::run(),
        Some("gpu") => gpu::run(),
        _ => {
            eprintln!("browse-engine is started by Smalt");
            std::process::exit(2);
        }
    }
}
