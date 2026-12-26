//! Reads novels the way the reader does and writes their lists.
//!
//!     cargo run -p kobo-characters --example casts -- LIST FOLDER OUT
//!
//! LIST has a novel to a line: its number, its author and its title, with tabs
//! between them. FOLDER holds the plain texts, each named by its number. A
//! novel already in OUT is not read again, and one the app would refuse gets
//! a file with nothing in it.

#[allow(dead_code)]
#[path = "../src/extract/mod.rs"]
mod extract;

use std::path::Path;
use std::{env, fs};

fn main() {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let [list, folder, out] = &arguments[..] else {
        eprintln!("casts LIST FOLDER OUT");
        return;
    };
    let list = fs::read_to_string(list).expect("the table of novels");
    for line in list.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let [number, author, title] = fields[..] else {
            continue;
        };
        let to = Path::new(out).join(format!("{number}.txt"));
        let Ok(text) = fs::read_to_string(Path::new(folder).join(format!("{number}.txt"))) else {
            continue;
        };
        if to.exists() {
            continue;
        }
        let mut reading = extract::Reading::new(extract::paragraphs(&text));
        while reading.step().is_some() {}
        let novel = reading.take();
        let list = if novel.has_people() {
            novel.list(title, author)
        } else {
            String::new()
        };
        fs::write(&to, list).expect("a list written");
        let chapters: u32 = novel
            .parts
            .iter()
            .map(|part| u32::from(part.chapters))
            .sum();
        println!(
            "{number}\t{}\t{chapters}\t{}\t{}\t{}\t{title}\t{}\t{}",
            novel.words,
            novel.people.len(),
            novel.gaps,
            novel.longest,
            if novel.tenths { "tenths" } else { "chapters" },
            if novel.has_people() { "kept" } else { "nobody" },
        );
    }
}
