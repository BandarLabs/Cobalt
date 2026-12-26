//! Every app in this repository names an icon that readers can draw.
//!
//! The publishing step refuses any other name, but it runs only after a merge.
//! Until then a reader shows a wrong name as the plain app icon, which nobody
//! notices in a list of many.

use std::{fs, path::Path};

#[test]
fn every_app_names_an_icon_that_a_reader_can_draw() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut seen = 0;
    let mut wrong = Vec::new();
    for folder in ["apps", "examples"] {
        for entry in fs::read_dir(root.join(folder)).expect("the apps folder") {
            let manifest = entry.expect("an app").path().join("cobalt-app.json");
            let Ok(text) = fs::read_to_string(&manifest) else {
                continue;
            };
            let (_, rest) = text
                .split_once("\"glyph\":")
                .unwrap_or_else(|| panic!("{} names no icon", manifest.display()));
            let name = rest.split('"').nth(1).expect("an icon name in quotes");
            seen += 1;
            if !kobo_app_store::is_public_glyph(name) {
                wrong.push(format!("{}: {name}", manifest.display()));
            }
        }
    }
    assert!(seen > 80, "only {seen} apps were found");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
