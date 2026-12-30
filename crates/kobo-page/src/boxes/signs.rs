//! What is known of the signs in formulas: the room around each one, and how it
//! grows. The list is that of the standard for formulas in pages. What is not in
//! it has the same room on both sides and stays as it is.

/// Where a sign stands to what is around it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Form {
    Before,
    Between,
    After,
}

/// What is known of a sign: the room around it in parts of 18 to the em, and
/// how it grows.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Known {
    pub apart: [u8; 2],
    is: u8,
}
impl Known {
    /// It grows with what is beside it.
    pub fn grows(self) -> bool {
        self.is & GROWS != 0
    }
    /// It grows as much above the middle of the line as below.
    pub fn even(self) -> bool {
        self.is & EVEN != 0
    }
    /// It is larger where there is room.
    pub fn large(self) -> bool {
        self.is & LARGE != 0
    }
    /// What is above and below it goes beside it where there is no room.
    pub fn moves(self) -> bool {
        self.is & MOVES != 0
    }
}
const GROWS: u8 = 1;
const EVEN: u8 = 2;
const LARGE: u8 = 4;
const MOVES: u8 = 8;
/// It grows along the line, whatever makes it grow.
const FLAT: u8 = 16;

/// What is known of a sign, or of a few that belong together, at some place. If
/// that is nothing, it is as at the first of the others that it is known at.
pub fn known(sign: &str, form: Form) -> Known {
    let all = [form, Form::Between, Form::After, Form::Before];
    let found = all.into_iter().find_map(|f| find(sign, f));
    found.unwrap_or(Known {
        apart: [5, 5],
        is: 0,
    })
}
fn find(sign: &str, form: Form) -> Option<Known> {
    let mut letters = sign.chars();
    let first = letters.next()?;
    match letters.next() {
        None => {}
        // A line through a sign makes no other one of it.
        Some('\u{338}' | '\u{20d2}') if letters.next().is_none() => {}
        Some(_) => {
            let apart = match (form, sign) {
                (Form::After, "!!" | "++" | "--") => 0,
                (Form::Before | Form::After, "||") => 0,
                (Form::Between, "||") => 5,
                (Form::Between, "&&") => 4,
                (Form::Between, "**" | "<>") => 3,
                _ => return None,
            };
            return Some(Known {
                apart: [apart; 2],
                is: 0,
            });
        }
    }
    // Two of Arabic are beyond the numbers in the list.
    if matches!(first, '\u{1eef0}' | '\u{1eef1}') {
        return (form == Form::After).then_some(Known {
            apart: [0; 2],
            is: GROWS | FLAT,
        });
    }
    let n = u16::try_from(u32::from(first)).ok()?;
    let mut groups = GROUPS.iter().filter(|g| g.form == form);
    groups.find(|g| g.has(n)).map(|g| Known {
        apart: g.apart,
        is: g.is,
    })
}
/// Whether a sign grows along the line and not across it, if it grows.
pub fn is_flat(sign: char) -> bool {
    matches!(sign, '\u{1eef0}' | '\u{1eef1}')
        || u16::try_from(u32::from(sign))
            .is_ok_and(|n| GROUPS.iter().any(|g| g.is & FLAT != 0 && g.has(n)))
}

/// Signs of which the same is known, from the first to the last of each
/// stretch.
struct Group {
    form: Form,
    apart: [u8; 2],
    is: u8,
    signs: &'static [(u16, u16)],
}
impl Group {
    fn has(&self, n: u16) -> bool {
        let i = self.signs.partition_point(|s| s.1 < n);
        self.signs.get(i).is_some_and(|s| s.0 <= n)
    }
}
static GROUPS: &[Group] = &[
    Group {
        form: Form::Between,
        apart: [0, 0],
        is: 0,
        signs: &[(0x5c, 0x5c), (0x2061, 0x2064), (0x2206, 0x2206)],
    },
    Group {
        form: Form::Between,
        apart: [0, 0],
        is: FLAT,
        signs: &[(0x5f, 0x5f)],
    },
    Group {
        form: Form::Between,
        apart: [0, 3],
        is: 0,
        signs: &[(0x2c, 0x2c), (0x3a, 0x3b)],
    },
    Group {
        form: Form::Between,
        apart: [3, 3],
        is: 0,
        signs: &[
            (0x25, 0x25),
            (0x2a, 0x2a),
            (0x2e, 0x2e),
            (0x3f, 0x40),
            (0xb7, 0xb7),
            (0xd7, 0xd7),
            (0x2022, 0x2022),
            (0x2043, 0x2043),
            (0x2217, 0x2219),
            (0x2240, 0x2240),
            (0x2297, 0x2297),
            (0x2299, 0x229b),
            (0x22a0, 0x22a1),
            (0x22ba, 0x22ba),
            (0x22c4, 0x22c7),
            (0x22c9, 0x22cc),
            (0x2305, 0x2306),
            (0x27cb, 0x27cb),
            (0x27cd, 0x27cd),
            (0x29c6, 0x29c8),
            (0x29d4, 0x29d7),
            (0x29e2, 0x29e2),
            (0x2a1d, 0x2a1e),
            (0x2a2f, 0x2a37),
            (0x2a3b, 0x2a3d),
            (0x2a3f, 0x2a3f),
            (0x2a50, 0x2a50),
            (0x2a64, 0x2a65),
            (0x2adc, 0x2add),
            (0x2afe, 0x2afe),
        ],
    },
    Group {
        form: Form::Between,
        apart: [3, 3],
        is: FLAT,
        signs: &[(0x5e, 0x5e)],
    },
    Group {
        form: Form::Between,
        apart: [4, 4],
        is: 0,
        signs: &[
            (0x2b, 0x2b),
            (0x2d, 0x2d),
            (0x2f, 0x2f),
            (0xb1, 0xb1),
            (0xf7, 0xf7),
            (0x2044, 0x2044),
            (0x2212, 0x2216),
            (0x2227, 0x222a),
            (0x2236, 0x2236),
            (0x2238, 0x2238),
            (0x228c, 0x228e),
            (0x2293, 0x2296),
            (0x2298, 0x2298),
            (0x229d, 0x229f),
            (0x22bb, 0x22bd),
            (0x22ce, 0x22cf),
            (0x22d2, 0x22d3),
            (0x2795, 0x2797),
            (0x29b8, 0x29b8),
            (0x29bc, 0x29bc),
            (0x29c4, 0x29c5),
            (0x29f5, 0x29fb),
            (0x2a1f, 0x2a2e),
            (0x2a38, 0x2a3a),
            (0x2a3e, 0x2a3e),
            (0x2a40, 0x2a4f),
            (0x2a51, 0x2a63),
            (0x2adb, 0x2adb),
            (0x2af6, 0x2af6),
            (0x2afb, 0x2afb),
            (0x2afd, 0x2afd),
        ],
    },
    Group {
        form: Form::Between,
        apart: [5, 5],
        is: 0,
        signs: &[(0x7c, 0x7c), (0x223c, 0x223c)],
    },
    Group {
        form: Form::Between,
        apart: [5, 5],
        is: FLAT,
        signs: &[(0x3d, 0x3d), (0x2198, 0x2199)],
    },
    Group {
        form: Form::Between,
        apart: [5, 5],
        is: GROWS,
        signs: &[
            (0x2191, 0x2191),
            (0x2193, 0x2193),
            (0x2195, 0x2195),
            (0x219f, 0x219f),
            (0x21a1, 0x21a1),
            (0x21a5, 0x21a5),
            (0x21a7, 0x21a8),
            (0x21b0, 0x21b3),
            (0x21b5, 0x21b5),
            (0x21be, 0x21bf),
            (0x21c2, 0x21c3),
            (0x21c5, 0x21c5),
            (0x21c8, 0x21c8),
            (0x21ca, 0x21ca),
            (0x21d1, 0x21d1),
            (0x21d3, 0x21d3),
            (0x21d5, 0x21d5),
            (0x21de, 0x21df),
            (0x21e1, 0x21e1),
            (0x21e3, 0x21e3),
            (0x21e7, 0x21e7),
            (0x21e9, 0x21ef),
            (0x21f3, 0x21f3),
            (0x21f5, 0x21f5),
            (0x27f0, 0x27f1),
            (0x2908, 0x290b),
            (0x2912, 0x2913),
            (0x2934, 0x2937),
            (0x2949, 0x2949),
            (0x294c, 0x294d),
            (0x294f, 0x294f),
            (0x2951, 0x2951),
            (0x2954, 0x2955),
            (0x2958, 0x2959),
            (0x295c, 0x295d),
            (0x2960, 0x2961),
            (0x2963, 0x2963),
            (0x2965, 0x2965),
            (0x296e, 0x296f),
            (0x297e, 0x297f),
            (0x2b06, 0x2b07),
            (0x2b0d, 0x2b11),
            (0x2b61, 0x2b61),
            (0x2b63, 0x2b63),
            (0x2b65, 0x2b65),
            (0x2b6b, 0x2b6b),
            (0x2b6d, 0x2b6d),
            (0x2b71, 0x2b71),
            (0x2b73, 0x2b73),
            (0x2b7b, 0x2b7b),
            (0x2b7d, 0x2b7d),
            (0x2b81, 0x2b81),
            (0x2b83, 0x2b83),
            (0x2b85, 0x2b85),
            (0x2b87, 0x2b87),
            (0x2ba0, 0x2baf),
            (0x2bb8, 0x2bb8),
        ],
    },
    Group {
        form: Form::Between,
        apart: [5, 5],
        is: GROWS | FLAT,
        signs: &[
            (0x2190, 0x2190),
            (0x2192, 0x2192),
            (0x2194, 0x2194),
            (0x219a, 0x219e),
            (0x21a0, 0x21a0),
            (0x21a2, 0x21a4),
            (0x21a6, 0x21a6),
            (0x21a9, 0x21ae),
            (0x21b4, 0x21b4),
            (0x21b9, 0x21b9),
            (0x21bc, 0x21bd),
            (0x21c0, 0x21c1),
            (0x21c4, 0x21c4),
            (0x21c6, 0x21c7),
            (0x21c9, 0x21c9),
            (0x21cb, 0x21d0),
            (0x21d2, 0x21d2),
            (0x21d4, 0x21d4),
            (0x21da, 0x21dd),
            (0x21e0, 0x21e0),
            (0x21e2, 0x21e2),
            (0x21e4, 0x21e6),
            (0x21e8, 0x21e8),
            (0x21f0, 0x21f0),
            (0x21f4, 0x21f4),
            (0x21f6, 0x21ff),
            (0x2794, 0x2794),
            (0x2799, 0x2799),
            (0x279b, 0x27a1),
            (0x27a5, 0x27a6),
            (0x27a8, 0x27af),
            (0x27b1, 0x27b1),
            (0x27b3, 0x27b3),
            (0x27b5, 0x27b5),
            (0x27b8, 0x27b8),
            (0x27ba, 0x27be),
            (0x27f4, 0x27ff),
            (0x2900, 0x2907),
            (0x290c, 0x2911),
            (0x2914, 0x2920),
            (0x2942, 0x2948),
            (0x294a, 0x294b),
            (0x294e, 0x294e),
            (0x2950, 0x2950),
            (0x2952, 0x2953),
            (0x2956, 0x2957),
            (0x295a, 0x295b),
            (0x295e, 0x295f),
            (0x2962, 0x2962),
            (0x2964, 0x2964),
            (0x2966, 0x296d),
            (0x2970, 0x2975),
            (0x297c, 0x297d),
            (0x2b04, 0x2b05),
            (0x2b0c, 0x2b0c),
            (0x2b30, 0x2b3e),
            (0x2b40, 0x2b4c),
            (0x2b60, 0x2b60),
            (0x2b62, 0x2b62),
            (0x2b64, 0x2b64),
            (0x2b6a, 0x2b6a),
            (0x2b6c, 0x2b6c),
            (0x2b70, 0x2b70),
            (0x2b72, 0x2b72),
            (0x2b7a, 0x2b7a),
            (0x2b7c, 0x2b7c),
            (0x2b80, 0x2b80),
            (0x2b82, 0x2b82),
            (0x2b84, 0x2b84),
            (0x2b86, 0x2b86),
            (0x2b95, 0x2b95),
        ],
    },
    Group {
        form: Form::After,
        apart: [0, 0],
        is: 0,
        signs: &[
            (0x21, 0x22),
            (0x25, 0x27),
            (0x60, 0x60),
            (0xa8, 0xa8),
            (0xb0, 0xb0),
            (0xb2, 0xb4),
            (0xb8, 0xb9),
            (0x2ca, 0x2cb),
            (0x2d8, 0x2da),
            (0x2dd, 0x2dd),
            (0x311, 0x311),
            (0x2019, 0x201b),
            (0x201d, 0x201f),
            (0x2032, 0x2037),
            (0x2057, 0x2057),
            (0x20db, 0x20dc),
            (0x23cd, 0x23cd),
        ],
    },
    Group {
        form: Form::After,
        apart: [0, 0],
        is: GROWS | FLAT,
        signs: &[
            (0x5e, 0x5f),
            (0x7e, 0x7e),
            (0xaf, 0xaf),
            (0x2c6, 0x2c7),
            (0x2c9, 0x2c9),
            (0x2cd, 0x2cd),
            (0x2dc, 0x2dc),
            (0x2f7, 0x2f7),
            (0x302, 0x302),
            (0x203e, 0x203e),
            (0x2322, 0x2323),
            (0x23b4, 0x23b5),
            (0x23dc, 0x23e1),
        ],
    },
    Group {
        form: Form::After,
        apart: [0, 0],
        is: GROWS | EVEN,
        signs: &[
            (0x29, 0x29),
            (0x5d, 0x5d),
            (0x7c, 0x7d),
            (0x2016, 0x2016),
            (0x2309, 0x2309),
            (0x230b, 0x230b),
            (0x232a, 0x232a),
            (0x2773, 0x2773),
            (0x27e7, 0x27e7),
            (0x27e9, 0x27e9),
            (0x27eb, 0x27eb),
            (0x27ed, 0x27ed),
            (0x27ef, 0x27ef),
            (0x2980, 0x2980),
            (0x2984, 0x2984),
            (0x2986, 0x2986),
            (0x2988, 0x2988),
            (0x298a, 0x298a),
            (0x298c, 0x298c),
            (0x298e, 0x298e),
            (0x2990, 0x2990),
            (0x2992, 0x2992),
            (0x2994, 0x2994),
            (0x2996, 0x2996),
            (0x2998, 0x2999),
            (0x29d9, 0x29d9),
            (0x29db, 0x29db),
            (0x29fd, 0x29fd),
        ],
    },
    Group {
        form: Form::Before,
        apart: [0, 0],
        is: 0,
        signs: &[
            (0x21, 0x21),
            (0x2b, 0x2b),
            (0x2d, 0x2d),
            (0xac, 0xac),
            (0xb1, 0xb1),
            (0x2018, 0x2018),
            (0x201c, 0x201c),
            (0x2200, 0x2201),
            (0x2203, 0x2204),
            (0x2207, 0x2207),
            (0x2212, 0x2213),
            (0x221f, 0x2222),
            (0x2234, 0x2235),
            (0x223c, 0x223c),
            (0x22be, 0x22bf),
            (0x2310, 0x2310),
            (0x2319, 0x2319),
            (0x2795, 0x2796),
            (0x27c0, 0x27c0),
            (0x299b, 0x29af),
            (0x2aec, 0x2aed),
        ],
    },
    Group {
        form: Form::Before,
        apart: [0, 0],
        is: GROWS | EVEN,
        signs: &[
            (0x28, 0x28),
            (0x5b, 0x5b),
            (0x7b, 0x7c),
            (0x2016, 0x2016),
            (0x2308, 0x2308),
            (0x230a, 0x230a),
            (0x2329, 0x2329),
            (0x2772, 0x2772),
            (0x27e6, 0x27e6),
            (0x27e8, 0x27e8),
            (0x27ea, 0x27ea),
            (0x27ec, 0x27ec),
            (0x27ee, 0x27ee),
            (0x2980, 0x2980),
            (0x2983, 0x2983),
            (0x2985, 0x2985),
            (0x2987, 0x2987),
            (0x2989, 0x2989),
            (0x298b, 0x298b),
            (0x298d, 0x298d),
            (0x298f, 0x298f),
            (0x2991, 0x2991),
            (0x2993, 0x2993),
            (0x2995, 0x2995),
            (0x2997, 0x2997),
            (0x2999, 0x2999),
            (0x29d8, 0x29d8),
            (0x29da, 0x29da),
            (0x29fc, 0x29fc),
        ],
    },
    Group {
        form: Form::Before,
        apart: [3, 0],
        is: 0,
        signs: &[(0x2145, 0x2146), (0x2202, 0x2202), (0x221a, 0x221c)],
    },
    Group {
        form: Form::Before,
        apart: [3, 3],
        is: EVEN | LARGE,
        signs: &[(0x222b, 0x2233), (0x2a0b, 0x2a1c)],
    },
    Group {
        form: Form::Before,
        apart: [3, 3],
        is: EVEN | LARGE | MOVES,
        signs: &[
            (0x220f, 0x2211),
            (0x22c0, 0x22c3),
            (0x2a00, 0x2a0a),
            (0x2a1d, 0x2a1e),
            (0x2afc, 0x2afc),
            (0x2aff, 0x2aff),
        ],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sign_is_known_by_where_it_stands_or_else_by_where_it_usually_does() {
        let bar = [Form::Before, Form::Between, Form::After].map(|f| known("|", f).grows());
        assert_eq!(bar, [true, false, true]);
        assert_eq!(known("-", Form::Before).apart, [0, 0]);
        assert_eq!(known("-", Form::Between).apart, [4, 4]);
        assert_eq!(known(",", Form::Between).apart, [0, 3]);
        // It stands between two things in every formula, so it is known there.
        assert_eq!(known("\u{d7}", Form::After).apart, [3, 3]);
        // Nobody knows these, and one with a line through it is like the other.
        assert_eq!(known("sin", Form::Between).apart, [5, 5]);
        assert_eq!(known("\u{22c9}\u{20d2}", Form::Between).apart, [3, 3]);
        let sum = known("\u{2211}", Form::Between);
        assert!(sum.large() && sum.moves() && sum.even() && !sum.grows());
        assert!(is_flat('\u{2192}') && !is_flat('\u{2191}') && !is_flat('('));
    }
    #[test]
    fn the_stretches_of_the_list_are_in_order() {
        for g in GROUPS {
            assert!(g.signs.iter().all(|s| s.0 <= s.1));
            assert!(g.signs.windows(2).all(|w| w[0].1 < w[1].0));
        }
    }
}
