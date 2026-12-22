//! The desktop's Last backup row must work even with no address for the reader.
use std::{fs, process::Command};

#[test]
fn saved_reader_history_only_needs_the_local_serial() {
    let home = std::env::temp_dir().join(format!("kobo-history-{}", std::process::id()));
    let folder = home.join("kobo/backups/N365TEST/20261220T143005Z");
    fs::create_dir_all(&folder).unwrap();
    fs::write(home.join("readers"), "reader=Clara BW\nserial=N365TEST\n").unwrap();
    fs::write(
        folder.join("manifest.tsv"),
        format!("{}\t42\tstate/test\n", "a".repeat(64)),
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_kobo"))
        .env("KOBO_CONFIG_DIR", &home)
        .env("XDG_DATA_HOME", &home)
        .args(["backup", "last", "--reader", "Clara BW", "--json"])
        .output()
        .unwrap();
    fs::remove_dir_all(home).unwrap();
    assert!(result.status.success(), "{result:?}");
    let row: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(row["data"]["bytes"], 42);
    assert_eq!(
        std::path::Path::new(row["data"]["folder"].as_str().unwrap()),
        folder
    );
}
