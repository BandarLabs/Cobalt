//! The memos the first screen offers.
//!
//! There are nearly ten thousand, most of them read by the few people building
//! the thing they describe. These are the ones other memos stand on, the ones
//! that explain how the rest are written, and a few published on the first of
//! April. The numbers are chosen by hand. What is said about them is copied
//! from the published list by `tools/picks.py`, so it is there before the
//! reader has been online.

use crate::index::Index;

/// A subject and its memos, in the order they are worth reading.
pub struct Shelf {
    pub name: &'static str,
    pub memos: &'static [u32],
}

pub const SHELVES: [Shelf; 8] = [
    Shelf {
        name: "Where it began",
        memos: &[1, 20, 768, 791, 793, 1958],
    },
    Shelf {
        name: "Moving packets",
        memos: &[9293, 8200, 9000, 2131, 826, 4271],
    },
    Shelf {
        name: "Names and addresses",
        memos: &[1034, 1035, 8484, 4291],
    },
    Shelf {
        name: "The web",
        memos: &[3986, 9110, 9111, 9112, 9113, 9114, 6455],
    },
    Shelf {
        name: "Mail",
        memos: &[5321, 5322, 2045, 6376],
    },
    Shelf {
        name: "Keeping it private",
        memos: &[9846, 5280, 4251, 8555],
    },
    Shelf {
        name: "Data and how it is written",
        memos: &[8259, 3629, 4180, 3339, 9562, 2119],
    },
    Shelf {
        name: "First of April",
        memos: &[1149, 2549, 2324, 3514, 1925],
    },
];

/// The entries of the memos above.
pub fn entries() -> Index {
    Index::from_bytes(include_bytes!("picks.txt").to_vec()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_memo_offered_has_an_entry_and_a_plain_text_copy() {
        let entries = entries();
        for shelf in &SHELVES {
            for number in shelf.memos {
                let entry = entries.entry(*number).expect("an entry");
                assert!(!entry.title.is_empty() && entry.has_text, "RFC {number}");
            }
        }
    }

    #[test]
    fn no_memo_is_offered_twice() {
        let mut numbers: Vec<u32> = SHELVES
            .iter()
            .flat_map(|shelf| shelf.memos.iter().copied())
            .collect();
        let offered = numbers.len();
        numbers.sort_unstable();
        numbers.dedup();
        assert_eq!(numbers.len(), offered);
    }
}
