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
mod memory;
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

/// Whether what has panicked is only a picture. All that is decoded is caught
/// where it was asked for, in the threads of a page that have no name of their
/// own too: those are the helpers, and what a decoder starts.
fn goes_on(is_page: bool) -> bool {
    is_page && (kobo_paint::careful::is_at_work() || std::thread::current().name().is_none())
}
/// Ends the process at any other panic. Were only the thread to end, others
/// would wait for it, and nobody would start again what it was there for.
fn ends_at_a_panic(is_page: bool) {
    let tell = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |why| {
        tell(why);
        if !goes_on(is_page) {
            std::process::abort();
        }
    }));
}

fn main() {
    let is = std::env::args().nth(1);
    ends_at_a_panic(is.as_deref() == Some("page"));
    match is.as_deref() {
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

#[cfg(test)]
mod tests {
    use kobo_paint::careful::or_none;
    use std::os::unix::process::ExitStatusExt;

    /// Not a test by itself: what one of the processes below does.
    #[test]
    fn panics_as_it_is_told() {
        let Ok(how) = std::env::var("SMALT_PANICS") else {
            return;
        };
        super::ends_at_a_panic(how != "net");
        let work = move || {
            let broken = || -> Option<()> { panic!("a broken file") };
            // Some decoders share their work with threads of their own.
            let shared = || std::thread::scope(|s| s.spawn(broken).join().unwrap());
            match &*how {
                "picture" => assert!(or_none(broken).or(or_none(shared)).is_none()),
                _ => broken().unwrap(),
            }
        };
        let page = std::thread::Builder::new().name("page".into());
        page.spawn(work).unwrap().join().unwrap();
        println!("it goes on");
    }

    #[test]
    fn a_broken_picture_is_only_that_and_any_other_panic_ends_the_process() {
        for (how, goes_on) in [("picture", true), ("page", false), ("net", false)] {
            let me = std::env::current_exe().unwrap();
            let out = std::process::Command::new(me)
                .args(["--exact", "tests::panics_as_it_is_told", "--nocapture"])
                .env("SMALT_PANICS", how)
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&out.stdout).contains("it goes on");
            assert_eq!(said, goes_on, "{how}");
            assert_eq!(out.status.signal().is_none(), goes_on, "{how}");
        }
    }
}
