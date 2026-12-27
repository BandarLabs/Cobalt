//! The patterns that come with Needles.
//!
//! Somebody who opens a row counter for the first time has nothing to count
//! until a pattern is in front of them, and sending one takes a computer. These
//! are here so the first thing the application asks for is a tap. They are
//! written for it, so there is no licence to honour and nothing to fetch.

/// One pattern, and what the list says about it.
pub struct Included {
    /// Stands where a sent pattern has its shelf file. No sent pattern can
    /// have this name, since those all begin with `pattern`.
    pub file: &'static str,
    pub title: &'static str,
    pub detail: &'static str,
    pub text: &'static str,
}

pub const INCLUDED: [Included; 3] = [
    Included {
        file: "included-garter-stitch-scarf.md",
        title: "Garter stitch scarf",
        detail: "Beginner \u{b7} knitted flat",
        text: include_str!("../patterns/garter-stitch-scarf.md"),
    },
    Included {
        file: "included-ribbed-hat.md",
        title: "Ribbed hat",
        detail: "Easy \u{b7} knitted in the round",
        text: include_str!("../patterns/ribbed-hat.md"),
    },
    Included {
        file: "included-plain-socks.md",
        title: "Plain socks",
        detail: "Intermediate \u{b7} cuff down",
        text: include_str!("../patterns/plain-socks.md"),
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    /// The number that ends `sentence`, as in `72 stitches`.
    fn said(text: &str, sentence: &str) -> u32 {
        let at = text.find(sentence).unwrap_or_else(|| panic!("{sentence}"));
        text[..at]
            .split_whitespace()
            .last()
            .and_then(|word| word.parse().ok())
            .unwrap_or_else(|| panic!("no number before {sentence}"))
    }

    fn pattern(title: &str) -> &'static str {
        INCLUDED
            .iter()
            .find(|pattern| pattern.title == title)
            .expect("an included pattern")
            .text
    }

    #[test]
    fn every_included_pattern_opens_under_its_own_title_with_sections_to_count() {
        for included in &INCLUDED {
            let (title, sections) = crate::parse_pattern(included.text.as_bytes());
            assert_eq!(title.as_deref(), Some(included.title));
            assert!(sections.len() >= 3, "{}: {sections:?}", included.title);
            assert!(!crate::is_pattern_file(included.file));
            assert!(included.text.is_ascii(), "{}", included.title);
        }
    }

    #[test]
    fn the_scarf_is_as_long_as_its_rows_make_it() {
        let text = pattern("Garter stitch scarf");
        assert_eq!(said(text, " stitches. Leave a tail"), 18 * 8 / 4);
        assert_eq!(said(text, " rows, or stop"), 36 * 60 / 4);
    }

    /// Each decrease round is worked on what the one before it left.
    #[test]
    fn the_hats_crown_comes_down_to_the_stitches_each_round_says() {
        let text = pattern("Ribbed hat");
        let cast_on = said(text, " stitches loosely");
        assert_eq!(cast_on % 4, 0, "the rib does not meet");
        // [k2, p2tog] takes four stitches and leaves three.
        let first = cast_on / 4 * 3;
        assert!(text.contains(&format!("Round 1: [k2, p2tog]. {first} stitches.")));
        // [k2tog, p1] takes three and leaves two.
        let second = first / 3 * 2;
        assert!(text.contains(&format!("Round 4: [k2tog, p1]. {second} stitches.")));
        // [k2tog] halves them.
        assert!(text.contains(&format!("Round 7: [k2tog]. {} stitches.", second / 2)));
        assert!(text.contains(&format!("Round 9: [k2tog]. {} stitches.", second / 4)));
        assert_eq!(said(text, " stitches, pull tight"), second / 4);
        // 26 rounds are 4 inches, and the hat is 7 inches deep.
        assert_eq!(
            said(text, " rounds, or until the hat"),
            (26 * 7_u32).div_ceil(4)
        );
    }

    /// Follows the short rows of the heel, then the gusset and the toe, a
    /// stitch at a time, and holds the pattern to what is left.
    #[test]
    fn the_socks_heel_gusset_and_toe_use_every_stitch_they_say() {
        let text = pattern("Plain socks");
        let cast_on = said(text, " stitches loosely");
        assert_eq!(cast_on, 64);
        let heel = cast_on / 2;

        // Row 1: sl 1, k16, ssk, k1 is 20 of the heel's stitches, two of them
        // made one. Row 2: sl 1, p3, p2tog, p1 comes back over the middle.
        let (mut middle, mut rows) = (1 + 16 + 1 + 1, 1);
        let (mut left, mut right) = (heel - 20, middle - 7);
        middle = 1 + 3 + 1 + 1;
        rows += 1;
        assert_eq!(left, right, "the turn is not in the middle of the heel");
        while left > 0 || right > 0 {
            // The stitch before the gap and the one after it become one, and
            // one more is worked: the middle grows by one, a side loses two.
            left -= 2;
            middle += 1;
            right -= 2;
            middle += 1;
            rows += 2;
        }
        assert_eq!(rows, said(text, " rows in all. 18 stitches"));
        assert_eq!(middle, said(text, " stitches are left.\n\n## Gusset"));

        let picked_up = said(text, " stitches along the side of the flap");
        assert_eq!(picked_up, 32 / 2, "one for every two rows of the flap");
        let sole = middle / 2 + picked_up;
        let round = 2 * sole + heel;
        assert_eq!(said(text, " stitches on needle 1, 32 on"), sole);
        assert_eq!(said(text, " in all. The round now starts"), round);
        // One plain round, then a decrease round and a plain one, two
        // stitches at a time.
        let rounds = 1 + 2 * ((round - cast_on) / 2);
        assert_eq!(said(text, " rounds in all.\n\n## Foot"), rounds);

        // Four stitches go every other round, then every round.
        assert_eq!(
            said(text, " rounds. Then work round 1"),
            2 * (cast_on - 32) / 4
        );
        assert_eq!(
            32 - 4 * 4,
            said(text, " stitches are left.\n\nWith needle 3")
        );
    }
}
