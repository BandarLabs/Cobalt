//! What the runtime decides about the cable link, apart from the link
//! itself, which is `kobo_abi::cable`.
//!
//! The link is the reader's SSH server offered down the USB cable. It is
//! exactly as open as that server is over Wi-Fi and no more, and the one
//! thing decided here is when it is worth offering at all: only on a reader
//! that a computer has left its key on. A reader nobody has set up from a
//! computer has nothing a computer could do over the link, so its USB port
//! is left alone.

use std::fs;
use std::path::Path;

/// The USB product shared by the serial, keyboard and MIDI interfaces.
/// Host pairing still follows the serial number, even for two identical readers.
#[must_use]
pub fn product(model: &str) -> String {
    let name = model.strip_prefix("Kobo ").unwrap_or(model);
    format!("Cobalt on {name}")
}

/// The reader's serial as the cable link announces it: the first field of
/// the reader's version file, cut down to letters and digits.
///
/// The computer finds a reader's line by this, and a serial number is the
/// one name a saved reader already has on the computer. It is no more than
/// the reader's own storage mode tells any computer it is plugged into.
#[must_use]
pub fn serial(version_file: &str) -> String {
    version_file
        .split(',')
        .next()
        .unwrap_or_default()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect()
}

/// Whether any of `files` holds a key, which is a line that is neither
/// blank nor a note.
#[must_use]
pub fn key_is_kept(files: &[&Path]) -> bool {
    files.iter().any(|file| {
        fs::read_to_string(file).is_ok_and(|text| {
            text.lines()
                .map(str::trim)
                .any(|line| !line.is_empty() && !line.starts_with('#'))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::{key_is_kept, product, serial};
    use std::fs;

    #[test]
    fn the_cable_announces_the_model_without_the_kobo_prefix() {
        for profile in [kobo_profile::CLARA_BW_391, kobo_profile::CLARA_BW_395] {
            assert_eq!(product(profile.model), "Cobalt on Clara BW");
        }
        assert_eq!(
            product(kobo_profile::LIBRA_COLOUR_390.model),
            "Cobalt on Libra Colour"
        );
        assert_eq!(
            product(kobo_profile::TOLINO_SHINE_5_T302.model),
            "Cobalt on Tolino Shine 5"
        );
    }

    #[test]
    fn the_serial_is_the_first_field_of_the_version_file_and_nothing_else() {
        assert_eq!(
            serial("N1234567890AB,4.9.77,4.46.23884,4.9.77,4.9.77,00000000-0000\n"),
            "N1234567890AB"
        );
        assert_eq!(serial(" N12-34/56 \n"), "N123456");
        assert_eq!(serial(""), "");
    }

    #[test]
    fn a_reader_counts_as_set_up_only_when_a_key_file_holds_a_key() {
        let folder =
            std::env::temp_dir().join(format!("cobalt-cable-link-keys-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let absent = folder.join("absent");
        let empty = folder.join("empty");
        let kept = folder.join("kept");
        fs::write(&empty, "\n# nothing here yet\n   \n").unwrap();
        fs::write(&kept, "# the owner's computer\nssh-ed25519 AAAA example\n").unwrap();
        assert!(!key_is_kept(&[&absent, &empty]));
        assert!(key_is_kept(&[&absent, &empty, &kept]));
        let _ = fs::remove_dir_all(&folder);
    }
}
