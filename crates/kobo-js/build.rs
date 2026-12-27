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
    files.sort();
    let mut table = String::from("&[\n");
    for file in files {
        let name = file.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let packed = miniz_oxide::deflate::compress_to_vec(&fs::read(&file)?, 10);
        let path = out.join(Path::new(name).with_extension("packed"));
        fs::write(&path, packed)?;
        let path = path.display().to_string();
        // Writing to a string cannot fail.
        let _ = writeln!(table, "    ({name:?}, include_bytes!({path:?})),");
    }
    table.push(']');
    fs::write(out.join("words.rs"), table)
}
