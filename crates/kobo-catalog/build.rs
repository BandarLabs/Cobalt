use std::{env, fmt::Write, fs, path::PathBuf};

fn main() {
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("crate path")).join("../..");
    let mut paths = Vec::new();
    for group in ["apps", "examples"] {
        let folder = root.join(group);
        println!("cargo:rerun-if-changed={}", folder.display());
        for entry in fs::read_dir(folder).expect("app directories") {
            let path = entry.expect("app directory").path().join("cobalt-app.json");
            if path.is_file() {
                paths.push(path);
            }
        }
    }
    paths.sort();
    let mut source = String::from("const SOURCES: &[&str] = &[\n");
    // Listed apart so that the runtime, which only asks which application
    // opens a link, does not carry every application's description with it.
    let mut links = String::from("const LINK_SOURCES: &[&str] = &[\n");
    for path in paths {
        println!("cargo:rerun-if-changed={}", path.display());
        let relative = path
            .strip_prefix(&root)
            .expect("manifest path under repo root")
            .to_str()
            .expect("UTF-8 manifest path");
        let line = format!(
            "include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/../../\", {relative:?})),"
        );
        writeln!(source, "{line}").expect("write source");
        if fs::read_to_string(&path)
            .expect("read manifest")
            .contains("\"opens_links\"")
        {
            writeln!(links, "{line}").expect("write link source");
        }
    }
    source.push_str("];\n");
    links.push_str("];\n");
    source.push_str(&links);
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").expect("output")).join("catalog.rs"),
        source,
    )
    .expect("write catalog sources");
}
