//! Packs the words of each language, which would take four times the room as
//! plain text and are needed by few pages.

use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::{env, fs, io};

fn main() -> io::Result<()> {
    println!("cargo::rerun-if-changed=words");
    println!("cargo::rerun-if-changed=build.rs");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap_or_default());
    let mut files: Vec<PathBuf> = fs::read_dir("words")?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<io::Result<_>>()?;
    files.retain(|file| file.extension().is_some_and(|e| e == "txt"));
    // A language before the ways its regions write it.
    files.sort_by_key(|file| file.with_extension(""));
    let mut table = String::from("&[\n");
    for file in files {
        let name = file.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let text = fs::read_to_string(&file)?;
        // The first line is all that has to be known of every language.
        let (head, words) = text.split_once('\n').unwrap_or((&text, ""));
        let mut head = head.split('|');
        let mut next = || head.next().unwrap_or("");
        let (language, script, regions, parent) = (next(), next(), next(), next());
        let packed = miniz_oxide::deflate::compress_to_vec(words.as_bytes(), 10);
        let path = out.join(Path::new(name).with_extension("packed"));
        fs::write(&path, packed)?;
        let path = path.display().to_string();
        // Writing to a string cannot fail.
        let _ = writeln!(
            table,
            "    Entry {{ name: {name:?}, language: {language:?}, script: {script:?}, \
             regions: {regions:?}, parent: {parent:?}, packed: include_bytes!({path:?}) }},"
        );
    }
    table.push(']');
    fs::write(out.join("words.rs"), table)
}
