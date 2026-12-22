//! Exercise the public command against a temporary simulator shelf.
use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn preview_sync_and_replay_with_a_pending_reader_edit() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("stash-sync-{}-{stamp}", std::process::id()));
    let folder = root.join("Clippings");
    let sim = root.join("sim");
    let state = sim.join(".state/stash");
    let manifest = sim.join("stash/manifest.v1");
    let note = folder.join("Note.md");
    let original = "---\nread: false\n---\n# Title\n";
    fs::create_dir_all(&folder).unwrap();
    fs::write(&note, original).unwrap();
    let run = |verb: &str, dry: bool, success: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_kobo"));
        command
            .env("KOBO_SIM_DATA", &sim)
            .args(["stash", verb])
            .arg(&folder)
            .arg("--sim");
        if dry {
            command.arg("--dry-run");
        }
        let output = command.output().unwrap();
        assert_eq!(output.status.success(), success, "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    run("sync", true, true);
    assert!(!manifest.exists());
    run("sync", false, true);
    let initial = fs::read(&manifest).unwrap();
    let shelf: serde_json::Value = serde_json::from_slice(&initial).unwrap();
    let edit = serde_json::json!({"edits":[{"path":"Note.md","read":true,"added_tags":["reviewed"],"source":shelf["notes"][0]["source"]}]});
    fs::create_dir_all(&state).unwrap();
    fs::write(state.join("stash-pending-v1"), edit.to_string()).unwrap();
    assert!(run("sync", true, true).contains("Would update"));
    assert_eq!(fs::read(&manifest).unwrap(), initial);
    assert_eq!(fs::read_to_string(&note).unwrap(), original);
    run("sync", false, true);
    let updated = fs::read_to_string(&note).unwrap();
    assert_eq!(
        updated,
        "---\nread: true\ntags:\n  - \"reviewed\"\n---\n# Title\n"
    );
    run("sync", false, true);
    assert_eq!(fs::read_to_string(&note).unwrap(), updated);
    // Restore the original while the reader still has the unacknowledged edit.
    fs::write(&note, original).unwrap();
    run("sync", false, false);
    run("sync", false, false);
    assert_eq!(fs::read_to_string(&note).unwrap(), original);
    fs::remove_dir_all(root).unwrap();
}
