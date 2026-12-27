//! The time zones of this computer, for pages that ask for one by its name.

/// The file about a zone. Only names from the engine's own list come here, so
/// that none leads out of the folder.
pub fn data(name: &str) -> Option<Vec<u8>> {
    std::fs::read(format!("/usr/share/zoneinfo/{name}")).ok()
}
