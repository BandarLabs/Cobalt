//! The owner's say over the memory a session sets up for itself.

/// Where the owner's choice about compressed swap is kept, beside the other
/// choices Settings reads. No screen sets it yet. It is here so a reader
/// that misbehaves with swap can be told to go without, and one of an
/// untried kind can be told to try, by writing one word to a file.
pub const SWAP_FILE: &str = "state/settings/swap";

/// How much memory could be given to an application now, in kilobytes, by the
/// kernel's own estimate: what is free and what it would let go of.
#[must_use]
pub fn free() -> Option<u64> {
    free_in(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

fn free_in(meminfo: &str) -> Option<u64> {
    meminfo
        .lines()
        .find_map(|line| line.strip_prefix("MemAvailable:"))?
        .trim()
        .strip_suffix("kB")?
        .trim()
        .parse()
        .ok()
}

/// What the owner chose: `on` or `off`, in any case and with space around
/// it. Anything else, a missing file included, is no choice.
#[must_use]
pub fn swap_choice(root: &std::path::Path) -> Option<bool> {
    let text = std::fs::read_to_string(root.join(SWAP_FILE)).ok()?;
    let word = text.trim();
    if word.eq_ignore_ascii_case("on") {
        Some(true)
    } else if word.eq_ignore_ascii_case("off") {
        Some(false)
    } else {
        None
    }
}

/// Whether this session sets up compressed swap. The owner's choice wins
/// either way. Without one, `proven` decides: it is true for the kind of
/// reader the swap was measured on and false for the rest, where a kernel
/// nobody has watched under memory pressure is not the place to find out
/// in the middle of somebody's book.
#[must_use]
pub fn swap_chosen(root: &std::path::Path, proven: bool) -> bool {
    swap_choice(root).unwrap_or(proven)
}

#[cfg(test)]
mod tests {
    use super::{free_in, swap_choice, swap_chosen, SWAP_FILE};

    #[test]
    fn what_can_be_given_out_is_read_from_the_kernels_own_estimate() {
        let said = "MemTotal:  448932 kB\nMemFree:  67972 kB\nMemAvailable:   295148 kB\n";
        assert_eq!(free_in(said), Some(295_148));
        assert_eq!(free_in("MemTotal: 448932 kB\n"), None);
    }

    fn root(name: &str) -> std::path::PathBuf {
        let root =
            std::env::temp_dir().join(format!("kobo-swap-choice-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    #[test]
    fn without_a_choice_a_measured_reader_gets_swap_and_an_untried_one_does_not() {
        let root = root("none");
        assert!(swap_chosen(&root, true));
        assert!(!swap_chosen(&root, false));
        // Something that is neither word is no choice either.
        let file = root.join(SWAP_FILE);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "maybe\n").unwrap();
        assert_eq!(swap_choice(&root), None);
        assert!(swap_chosen(&root, true));
        assert!(!swap_chosen(&root, false));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_owners_word_wins_over_the_readers_default_either_way() {
        let root = root("word");
        let file = root.join(SWAP_FILE);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, " OFF\n").unwrap();
        assert!(!swap_chosen(&root, true));
        std::fs::write(&file, "on").unwrap();
        assert!(swap_chosen(&root, false));
        let _ = std::fs::remove_dir_all(&root);
    }
}
