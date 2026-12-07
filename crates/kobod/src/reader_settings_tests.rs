use super::*;
use std::path::PathBuf;

/// A record exactly as setup wrote it: its JSON library sorts the fields of
/// every object, so the order here is the one found on readers.
fn record(wifi_before: Option<&str>, sleep_before: Option<&str>) -> String {
    let previous =
        |value: Option<&str>| value.map_or_else(|| "null".to_owned(), |v| format!("\"{v}\""));
    format!(
        "{{\"settings\":[\
         {{\"applied\":\"true\",\"key\":\"ForceWifiOn\",\"previous\":{},\"section\":\"DeveloperSettings\"}},\
         {{\"applied\":\"90\",\"key\":\"AutoSleepMinutes\",\"previous\":{},\"section\":\"PowerOptions\"}}\
         ],\"version\":1}}",
        previous(wifi_before),
        previous(sleep_before)
    )
}

/// A book partition with a settings file and, when given, a setup record.
fn volume(name: &str, settings: &str, setup: Option<&str>) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "kobod-reader-settings-{name}-{}",
        std::process::id()
    ));
    let _ignored = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join(".kobo/Kobo")).unwrap();
    fs::write(root.join(SETTINGS), settings).unwrap();
    if let Some(setup) = setup {
        fs::create_dir_all(root.join(".adds/cobalt/state")).unwrap();
        fs::write(root.join(SETUP_RECORD), setup).unwrap();
    }
    root
}

fn settings_on(root: &Path) -> String {
    fs::read_to_string(root.join(SETTINGS)).unwrap()
}

#[test]
fn a_reader_set_up_before_gets_its_own_wifi_setting_back_once() {
    let root = volume(
        "once",
        "[DeveloperSettings]\nForceWifiOn=true\n\n[PowerOptions]\nAutoSleepMinutes=90\nFrontLightLevel=7\n",
        Some(&record(Some("false"), Some("5"))),
    );
    assert_eq!(
        restore_after_setup(&root).unwrap(),
        Some(vec![
            "DeveloperSettings/ForceWifiOn".to_owned(),
            "PowerOptions/AutoSleepMinutes".to_owned()
        ])
    );
    assert_eq!(
        settings_on(&root),
        "[DeveloperSettings]\nForceWifiOn=false\n\n[PowerOptions]\nAutoSleepMinutes=5\nFrontLightLevel=7\n"
    );
    assert!(!root.join(SETUP_RECORD).exists());
    // The second session finds no record and leaves a value set since alone.
    fs::write(
        root.join(SETTINGS),
        "[DeveloperSettings]\nForceWifiOn=true\n",
    )
    .unwrap();
    assert_eq!(restore_after_setup(&root).unwrap(), None);
    assert_eq!(
        settings_on(&root),
        "[DeveloperSettings]\nForceWifiOn=true\n"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_key_that_was_absent_before_setup_is_taken_out_again() {
    let root = volume(
        "absent",
        "[ApplicationPreferences]\nCurrentLocale=en_US\n\n[DeveloperSettings]\nForceWifiOn=true\n\n[PowerOptions]\nAutoSleepMinutes=90\n",
        Some(&record(None, None)),
    );
    assert_eq!(restore_after_setup(&root).unwrap().unwrap().len(), 2);
    let restored = settings_on(&root);
    assert!(!restored.contains("ForceWifiOn"), "{restored}");
    assert!(!restored.contains("AutoSleepMinutes"), "{restored}");
    assert!(restored.contains("CurrentLocale=en_US"), "{restored}");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_value_the_owner_chose_since_setup_is_kept_and_the_record_still_goes() {
    let settings =
        "[DeveloperSettings]\nForceWifiOn=false\n\n[PowerOptions]\nAutoSleepMinutes=15\n";
    let root = volume("owner", settings, Some(&record(Some("true"), Some("5"))));
    assert_eq!(restore_after_setup(&root).unwrap(), Some(Vec::new()));
    assert_eq!(settings_on(&root), settings);
    assert!(!root.join(SETUP_RECORD).exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_reader_with_no_record_and_one_of_the_two_keys_is_left_exactly_as_it_is() {
    let settings = "[DeveloperSettings]\nForceWifiOn=true\n";
    let root = volume("none", settings, None);
    assert_eq!(restore_after_setup(&root).unwrap(), None);
    assert_eq!(settings_on(&root), settings);
    assert!(root.join(SETUP_CHECKED).exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_reader_with_no_record_but_both_forced_values_gets_its_defaults_back_once() {
    let settings = "[DeveloperSettings]\nForceWifiOn=true\n\n[PowerOptions]\nAutoSleepMinutes=90\nFrontLightLevel=7\n";
    let root = volume("fingerprint", settings, None);
    fs::create_dir_all(root.join(".adds/cobalt/state")).unwrap();
    assert_eq!(
        restore_after_setup(&root).unwrap(),
        Some(vec![
            "DeveloperSettings/ForceWifiOn".to_owned(),
            "PowerOptions/AutoSleepMinutes".to_owned()
        ])
    );
    let after = settings_on(&root);
    assert!(!after.contains("ForceWifiOn"));
    assert!(!after.contains("AutoSleepMinutes"));
    assert!(after.contains("FrontLightLevel=7\n"));

    // The owner turns both back on from the computer; that is theirs.
    fs::write(root.join(SETTINGS), settings).unwrap();
    assert_eq!(restore_after_setup(&root).unwrap(), None);
    assert_eq!(settings_on(&root), settings);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_record_whose_original_was_already_the_forced_value_puts_the_default_back() {
    let settings = "[DeveloperSettings]\nForceWifiOn=true\n\n[PowerOptions]\nAutoSleepMinutes=90\n";
    let root = volume("stacked", settings, Some(&record(Some("true"), Some("90"))));
    assert_eq!(
        restore_after_setup(&root)
            .unwrap()
            .map(|changed| changed.len()),
        Some(2)
    );
    let after = settings_on(&root);
    assert!(!after.contains("ForceWifiOn"));
    assert!(!after.contains("AutoSleepMinutes"));
    assert!(!root.join(SETUP_RECORD).exists());
    assert!(root.join(SETUP_CHECKED).exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_record_that_cannot_be_read_changes_nothing_and_is_kept() {
    let settings = "[DeveloperSettings]\nForceWifiOn=true\n\n[PowerOptions]\nAutoSleepMinutes=90\n";
    for (name, broken) in [
        ("garbage", "not json".to_owned()),
        (
            "version",
            record(Some("false"), Some("5")).replace("\"version\":1", "\"version\":2"),
        ),
        (
            "applied",
            record(Some("false"), Some("5")).replace("\"90\"", "\"120\""),
        ),
        ("short", "{\"version\":1,\"settings\":[]}".to_owned()),
        ("newline", record(Some("false\\nX=1"), Some("5"))),
    ] {
        let root = volume(name, settings, Some(&broken));
        assert!(restore_after_setup(&root).is_err(), "{name}");
        assert_eq!(settings_on(&root), settings, "{name}");
        assert!(root.join(SETUP_RECORD).exists(), "{name}");
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn a_key_written_twice_changes_nothing_and_the_record_is_kept() {
    let settings = "[DeveloperSettings]\nForceWifiOn=true\nForceWifiOn=true\n\n[PowerOptions]\nAutoSleepMinutes=90\n";
    let root = volume("twice", settings, Some(&record(Some("false"), Some("5"))));
    let error = restore_after_setup(&root).unwrap_err();
    assert!(error.contains("more than once"), "{error}");
    assert_eq!(settings_on(&root), settings);
    assert!(root.join(SETUP_RECORD).exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn the_runtime_reads_the_record_where_setup_wrote_it() {
    // Setup wrote under its install folder on the book partition; the runtime
    // finds the book partition at /mnt/onboard. Both have to name one file.
    assert_eq!(SETUP_RECORD, ".adds/cobalt/state/setup-settings-v1.json");
    assert_eq!(
        Path::new("/mnt/onboard").join(SETTINGS),
        Path::new(crate::power::READER_SETTINGS)
    );
}

#[test]
fn an_existing_key_is_replaced_in_place_and_nothing_else_moves() {
    let before = "[ApplicationPreferences]\nCurrentLocale=en_US\n\n[DeveloperSettings]\nForceWifiOn=false\n\n[PowerOptions]\nAutoColorEnabled=true\n";
    let after = set_setting(before, "DeveloperSettings", "ForceWifiOn", "true");
    assert!(after.contains("ForceWifiOn=true"));
    assert!(!after.contains("ForceWifiOn=false"));
    assert!(after.contains("CurrentLocale=en_US"));
    assert!(after.contains("AutoColorEnabled=true"));
    assert_eq!(after.lines().count(), before.lines().count());
}

#[test]
fn a_missing_key_joins_its_section_rather_than_starting_a_new_one() {
    let before = "[DeveloperSettings]\nSomething=1\n\n[PowerOptions]\nAutoColorEnabled=true\n";
    let after = set_setting(before, "DeveloperSettings", "ForceWifiOn", "true");
    assert_eq!(after.matches("[DeveloperSettings]").count(), 1);
    let developer = after.find("[DeveloperSettings]").expect("section");
    let power = after.find("[PowerOptions]").expect("section");
    let key = after.find("ForceWifiOn=true").expect("key");
    assert!(developer < key && key < power, "{after}");
}

#[test]
fn a_missing_section_is_appended_whole() {
    let before = "[PowerOptions]\nAutoColorEnabled=true\n";
    let after = set_setting(before, "DeveloperSettings", "ForceWifiOn", "true");
    assert!(
        after.contains("[DeveloperSettings]\nForceWifiOn=true"),
        "{after}"
    );
    assert!(after.contains("AutoColorEnabled=true"));
}

#[test]
fn an_empty_settings_file_gains_exactly_one_section() {
    let after = set_setting("", "DeveloperSettings", "ForceWifiOn", "true");
    assert_eq!(after, "[DeveloperSettings]\nForceWifiOn=true\n");
}

#[test]
fn setting_a_value_that_is_already_set_changes_nothing() {
    let before = "[DeveloperSettings]\nForceWifiOn=true\n";
    assert_eq!(
        set_setting(before, "DeveloperSettings", "ForceWifiOn", "true"),
        before
    );
}

#[test]
fn a_key_of_the_same_name_in_another_section_is_left_alone() {
    let before = "[Other]\nForceWifiOn=false\n\n[DeveloperSettings]\nX=1\n";
    let after = set_setting(before, "DeveloperSettings", "ForceWifiOn", "true");
    assert!(after.contains("[Other]\nForceWifiOn=false"), "{after}");
    assert_eq!(after.matches("ForceWifiOn").count(), 2);
    assert_eq!(
        setting_value(before, "DeveloperSettings", "ForceWifiOn"),
        Ok(None)
    );
}

#[test]
fn clearing_removes_only_the_named_key() {
    let before = "[DeveloperSettings]\nForceWifiOn=true\nSomething=1\n";
    let after = clear_setting(before, "DeveloperSettings", "ForceWifiOn");
    assert!(!after.contains("ForceWifiOn"));
    assert!(after.contains("Something=1"));
    assert!(after.contains("[DeveloperSettings]"));
}

#[test]
fn setting_then_clearing_returns_the_original() {
    let before =
        "[ApplicationPreferences]\nCurrentLocale=en_US\n\n[PowerOptions]\nAutoColorEnabled=true\n";
    let set = set_setting(before, "DeveloperSettings", "ForceWifiOn", "true");
    let cleared = clear_setting(&set, "DeveloperSettings", "ForceWifiOn");
    assert!(cleared.contains("CurrentLocale=en_US"));
    assert!(!cleared.contains("ForceWifiOn"));
}

#[test]
fn a_dry_run_hears_of_every_reader_the_real_run_would_change() {
    let forced = "[DeveloperSettings]\nForceWifiOn=true\n\n[PowerOptions]\nAutoSleepMinutes=90\n";
    let with_record = volume("pending-record", forced, Some(&record(None, None)));
    assert!(restore_pending(&with_record).unwrap());
    fs::remove_dir_all(with_record).unwrap();

    // No record, never looked at, both values forced: the cleanup without a
    // record would change it, so the dry run has to say so.
    let fingerprint = volume("pending-fingerprint", forced, None);
    assert!(restore_pending(&fingerprint).unwrap());
    restore_after_setup(&fingerprint).unwrap();
    fs::write(fingerprint.join(SETTINGS), forced).unwrap();
    assert!(
        !restore_pending(&fingerprint).unwrap(),
        "a reader already looked at keeps what the owner set since"
    );
    fs::remove_dir_all(fingerprint).unwrap();

    let only_wifi = volume(
        "pending-one",
        "[DeveloperSettings]\nForceWifiOn=true\n",
        None,
    );
    assert!(!restore_pending(&only_wifi).unwrap());
    fs::remove_dir_all(only_wifi).unwrap();
}

#[test]
fn a_settings_file_changed_while_being_put_back_is_left_as_the_owner_made_it() {
    let root = volume("moved", "[PowerOptions]\nAutoSleepMinutes=90\n", None);
    let path = root.join(SETTINGS);
    // Read as one thing, then the owner's own change lands before the rename.
    let owners = "[PowerOptions]\nAutoSleepMinutes=30\n";
    fs::write(&path, owners).unwrap();
    let refused = write_durably(
        &path,
        "[PowerOptions]\nAutoSleepMinutes=90\n",
        "[PowerOptions]\n",
    );
    assert!(refused.is_err());
    assert_eq!(settings_on(&root), owners);
    assert!(!path.with_extension("cobalt-settings-new").exists());
    fs::remove_dir_all(root).unwrap();
}
