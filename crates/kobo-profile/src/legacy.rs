//! Reader identification for the legacy i.MX investigation.
//!
//! These are retail identities, never display profiles. See
//! docs/testing/legacy-kobo.md for the source and test evidence.

/// Model specifications, independent of whether a working driver was found.
/// See docs/testing/legacy-kobo.md for the published feature tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frontlight {
    Absent,
    White,
    AdjustableWarmth,
}

/// A product whose stock kernel needs a separate application isolation path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LegacyReader {
    pub product_id: u16,
    pub prefix: &'static str,
    pub name: &'static str,
    pub mark: u8,
}

const fn reader(
    product_id: u16,
    prefix: &'static str,
    name: &'static str,
    mark: u8,
) -> LegacyReader {
    LegacyReader {
        product_id,
        prefix,
        name,
        mark,
    }
}

pub const READERS: [LegacyReader; 8] = [
    reader(360, "N514", "Kobo Aura", 5),
    reader(370, "N250", "Kobo Aura H2O", 5),
    reader(371, "N437", "Kobo Glo HD", 6),
    reader(372, "N587", "Kobo Touch 2.0", 6),
    reader(373, "N709", "Kobo Aura ONE", 6),
    reader(374, "N867", "Kobo Aura H2O Edition 2 v1", 6),
    reader(375, "N236", "Kobo Aura Edition 2 v1", 6),
    reader(381, "N709", "Kobo Aura ONE Limited Edition", 6),
];

/// Never infer a board revision from a shared serial prefix.
#[must_use]
pub fn identify(prefix: &str, product_id: Option<u16>) -> Option<&'static LegacyReader> {
    READERS
        .iter()
        .find(|r| r.prefix == prefix && Some(r.product_id) == product_id)
}

#[must_use]
pub fn from_identity(identity: &crate::IdentitySnapshot) -> Option<&'static LegacyReader> {
    identify(identity.serial_prefix.as_deref()?, identity.device_code)
}

impl LegacyReader {
    #[must_use]
    pub fn matches_kernel(&self, release: &str) -> bool {
        let base = release.split(['-', '+']).next().unwrap_or_default();
        matches!(
            (self.mark, base),
            (5, "2.6.35" | "2.6.35.3") | (6, "3.0.35")
        )
    }

    #[must_use]
    pub const fn frontlight(&self) -> Frontlight {
        match self.product_id {
            372 => Frontlight::Absent,
            373 | 374 | 381 => Frontlight::AdjustableWarmth,
            _ => Frontlight::White,
        }
    }

    #[must_use]
    pub fn blocker(&self) -> String {
        format!(
            "{} (product {}) is not supported yet. Cobalt cannot yet drive this display or isolate apps on the stock kernel.",
            self.name, self.product_id
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lighting_follows_the_product_including_both_aura_one_editions() {
        use Frontlight::{Absent, AdjustableWarmth, White};
        assert_eq!(
            READERS.map(|reader| reader.frontlight()),
            [
                White,
                White,
                White,
                Absent,
                AdjustableWarmth,
                AdjustableWarmth,
                White,
                AdjustableWarmth,
            ]
        );
    }

    #[test]
    fn named_products_stay_out_of_the_trial_until_isolation_and_display_are_ready() {
        for r in READERS {
            assert_eq!(identify(r.prefix, Some(r.product_id)), Some(&r));
            assert_eq!(identify(r.prefix, None), None);
            assert_eq!(identify("XXXX", Some(r.product_id)), None);
            assert_eq!(
                crate::provisional::UnsupportedFamily::from_product_id(r.product_id),
                Some(crate::provisional::UnsupportedFamily::OlderImx)
            );
        }
        assert_eq!(identify("N867", Some(378)), None);
        assert_eq!(identify("N236", Some(379)), None);
    }
}
