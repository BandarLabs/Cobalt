//! 24-hour or 12-hour time: the owner's choice in Settings.
//!
//! One word in the Settings application's own saved state, like light and
//! dark, so Settings changes it with an ordinary save. The runtime reads it
//! back whenever it writes a time, and passes it to each application it
//! starts.

use std::path::Path;

use kobo_ui::TimeFormat;

/// Where Settings keeps the choice, under the installation.
pub const TIME_FORMAT_FILE: &str = "state/settings/time-format";

/// The owner's choice, read afresh. A missing file, or one holding anything
/// but one of the two words, is a reader nobody asked, and stays on 24 hours.
#[must_use]
pub fn chosen(root: &Path) -> TimeFormat {
    std::fs::read_to_string(root.join(TIME_FORMAT_FILE))
        .ok()
        .and_then(|text| TimeFormat::from_word(&text))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reader_nobody_asked_stays_on_24_hours() {
        let root = std::env::temp_dir().join(format!("kobod-time-format-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(chosen(&root), TimeFormat::Hours24);

        let file = root.join(TIME_FORMAT_FILE);
        assert!(
            file.ends_with(kobo_policy::clock::TIME_FORMAT_KEY),
            "the runtime reads the key Settings saves"
        );
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "twelve\n").unwrap();
        assert_eq!(chosen(&root), TimeFormat::Hours24);
        std::fs::write(&file, "12\n").unwrap();
        assert_eq!(chosen(&root), TimeFormat::Hours12);
        let _ = std::fs::remove_dir_all(&root);
    }
}
