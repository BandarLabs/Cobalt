//! Admission for the separate pre-3.5 ARM supervision path. This does not
//! qualify a product for display writes or installation.
use super::COBALT_ROOT;
use std::path::Path;

fn matches_kernel(prefix: &str, product: Option<u16>, release: &str) -> bool {
    let Some(reader) = kobo_profile::legacy::identify(prefix, product) else {
        return false;
    };
    let base = release.split(['-', '+']).next().unwrap_or_default();
    matches!(
        (reader.mark, base),
        (5, "2.6.35" | "2.6.35.3") | (6, "3.0.35")
    )
}

// Only the daemon's verified Store bytes or a known, packaged built-in
// can reach this path. In particular the developer and shell routes stay out.
fn admitted(path: &Path, name: &str, signed: bool) -> bool {
    let root = Path::new(COBALT_ROOT);
    let binary = format!("kobo-{name}");
    if name == "terminal" || !super::valid_application_name(name) {
        return false;
    }
    if signed {
        return path == root.join("apps").join(name).join("bin").join(binary);
    }
    path == root.join("bin").join(binary)
        && (matches!(name, "launcher" | "books" | "settings" | "store")
            || crate::app_store::manages_builtin(name))
}

#[cfg(all(target_os = "linux", target_arch = "arm"))]
pub(super) fn select(path: &Path, name: &str, signed: bool) -> Result<bool, String> {
    let identity = kobo_hal::probe::probe_identity();
    if !matches_kernel(
        identity.serial_prefix.as_deref().unwrap_or_default(),
        identity.device_code,
        identity.kernel_release.as_deref().unwrap_or_default(),
    ) {
        return Ok(false);
    }
    if !kobo_abi::sandbox::is_root() || !admitted(path, name, signed) {
        return Err(format!(
            "legacy supervision requires an admitted app and a private jail for {name}"
        ));
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_boards_on_the_expected_kernel_family() {
        for reader in kobo_profile::legacy::READERS {
            let (expected, other) = if reader.mark == 5 {
                ("2.6.35.3-ntx", "3.0.35")
            } else {
                ("3.0.35+", "2.6.35.3")
            };
            let product = Some(reader.product_id);
            assert!(matches_kernel(reader.prefix, product, expected));
            assert!(!matches_kernel(reader.prefix, product, other));
            assert!(!matches_kernel(reader.prefix, product, "4.1.15"));
            assert!(!matches_kernel(reader.prefix, None, expected));
            assert!(!matches_kernel("N000", product, expected));
        }
        assert!(!matches_kernel("N867", Some(378), "3.0.35"));
        assert!(!matches_kernel("N236", Some(379), "3.0.35"));
        assert!(!matches_kernel("N250", Some(370), "2.6.350"));
    }

    #[test]
    fn signed_apps_and_packaged_builtins_only() {
        let root = Path::new(COBALT_ROOT);
        let path = root.join("apps/birds/bin/kobo-birds");
        assert!(admitted(&path, "birds", true));
        assert!(!admitted(&path, "birds", false));
        assert!(!admitted(&path, "other", true));
        assert!(!admitted(
            Path::new("/tmp/kobo-settings"),
            "settings",
            false
        ));
        for name in ["books", "launcher", "settings", "store", "brief"] {
            assert!(admitted(
                &root.join(format!("bin/kobo-{name}")),
                name,
                false
            ));
        }
        for name in ["terminal", "unknown"] {
            assert!(!admitted(
                &root.join(format!("bin/kobo-{name}")),
                name,
                false
            ));
        }
    }
}
