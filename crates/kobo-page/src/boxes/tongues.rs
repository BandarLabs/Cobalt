//! Numbers written as words of East Asian languages and of Ethiopia, which no
//! list of signs can describe.

/// Which ones are left out before a ten, a hundred or a thousand.
#[derive(Clone, Copy, PartialEq)]
enum Ones {
    /// None: each digit says how many there are.
    Kept,
    /// The one that a group of four digits below twenty begins with.
    First,
    /// All of them.
    Silent,
}
/// How a language says a number. Its digits are said in groups of four, each
/// with the name of what it counts.
struct Tongue {
    name: &'static str,
    /// From zero to nine.
    digits: [&'static str; 10],
    /// A thousand, a hundred and ten.
    tens: [&'static str; 3],
    /// A hundred million and ten thousand.
    groups: [&'static str; 2],
    ones: Ones,
    /// Whether empty places between digits are said.
    gaps: bool,
    /// What stands between two groups.
    between: &'static str,
    /// What stands before a number below zero.
    below: &'static str,
    /// What stands after a mark.
    after: &'static str,
}

const HAN: [&str; 10] = ["零", "一", "二", "三", "四", "五", "六", "七", "八", "九"];
const TENS: [&str; 3] = ["千", "百", "十"];
const KOREAN: &str = "마이너스 ";
const EASTERN: &str = "\u{3001}";
const TONGUES: &[Tongue] = &[
    Tongue {
        name: "japanese-informal",
        digits: ["〇", "一", "二", "三", "四", "五", "六", "七", "八", "九"],
        tens: TENS,
        groups: ["億", "万"],
        ones: Ones::Silent,
        gaps: false,
        between: "",
        below: "マイナス",
        after: EASTERN,
    },
    Tongue {
        name: "japanese-formal",
        digits: ["零", "壱", "弐", "参", "四", "伍", "六", "七", "八", "九"],
        tens: ["阡", "百", "拾"],
        groups: ["億", "萬"],
        ones: Ones::Kept,
        gaps: false,
        between: "",
        below: "マイナス",
        after: EASTERN,
    },
    Tongue {
        name: "korean-hangul-formal",
        digits: ["영", "일", "이", "삼", "사", "오", "육", "칠", "팔", "구"],
        tens: ["천", "백", "십"],
        groups: ["억", "만"],
        ones: Ones::Kept,
        gaps: false,
        between: " ",
        below: KOREAN,
        after: ", ",
    },
    Tongue {
        name: "korean-hanja-informal",
        digits: HAN,
        tens: TENS,
        groups: ["億", "萬"],
        ones: Ones::Silent,
        gaps: false,
        between: " ",
        below: KOREAN,
        after: ", ",
    },
    Tongue {
        name: "korean-hanja-formal",
        digits: ["零", "壹", "貳", "參", "四", "五", "六", "七", "八", "九"],
        tens: ["仟", "百", "拾"],
        groups: ["億", "萬"],
        ones: Ones::Kept,
        gaps: false,
        between: " ",
        below: KOREAN,
        after: ", ",
    },
    Tongue {
        name: "simp-chinese-informal",
        digits: HAN,
        tens: TENS,
        groups: ["亿", "万"],
        ones: Ones::First,
        gaps: true,
        between: "",
        below: "负",
        after: EASTERN,
    },
    Tongue {
        name: "simp-chinese-formal",
        digits: ["零", "壹", "贰", "叁", "肆", "伍", "陆", "柒", "捌", "玖"],
        tens: ["仟", "佰", "拾"],
        groups: ["亿", "万"],
        ones: Ones::Kept,
        gaps: true,
        between: "",
        below: "负",
        after: EASTERN,
    },
    Tongue {
        name: "trad-chinese-informal",
        digits: HAN,
        tens: TENS,
        groups: ["億", "萬"],
        ones: Ones::First,
        gaps: true,
        between: "",
        below: "負",
        after: EASTERN,
    },
    Tongue {
        name: "trad-chinese-formal",
        digits: ["零", "壹", "貳", "參", "肆", "伍", "陸", "柒", "捌", "玖"],
        tens: ["仟", "佰", "拾"],
        groups: ["億", "萬"],
        ones: Ones::Kept,
        gaps: true,
        between: "",
        below: "負",
        after: EASTERN,
    },
];
fn tongue(name: &str) -> Option<&'static Tongue> {
    // Some go by a shorter or an older name too.
    let name = match name {
        "cjk-ideographic" | "trad-chinese" => "trad-chinese-informal",
        "simp-chinese" => "simp-chinese-informal",
        "japanese" => "japanese-informal",
        "korean-hangul" => "korean-hangul-formal",
        "korean-hanja" => "korean-hanja-informal",
        n => n,
    };
    TONGUES.iter().find(|t| t.name == name)
}
/// What a language puts before a number below zero, and what after a mark.
/// `None` for a way of counting that is not one of these.
pub fn around(name: &str) -> Option<(&'static str, &'static str)> {
    match name {
        ETHIOPIC => Some(("-", "/ ")),
        NKO => Some(("-", " - ")),
        _ => tongue(name).map(|t| (t.below, t.after)),
    }
}
/// A number in the words of a way of counting.
pub fn say(name: &str, value: u32) -> Option<String> {
    if name == ETHIOPIC {
        return ethiopic(value);
    }
    if name == NKO {
        return Some(nko(value));
    }
    let t = tongue(name)?;
    if value == 0 {
        return Some(t.digits[0].into());
    }
    let mut out = String::new();
    // Whether places were empty since the last digit that was said.
    let mut gap = false;
    for (scale, group) in [(100_000_000, t.groups[0]), (10_000, t.groups[1]), (1, "")] {
        let here = value / scale % 10_000;
        if here == 0 {
            gap = true;
            continue;
        }
        if !out.is_empty() {
            out.push_str(t.between);
        }
        // Ten thousand is one word where ones are silent, but a hundred
        // million is not.
        let is_word = t.ones == Ones::Silent && here == 1 && scale == 10_000;
        if is_word && !t.between.is_empty() {
            out.push_str(group);
            continue;
        }
        for (unit, label) in [
            (1000, t.tens[0]),
            (100, t.tens[1]),
            (10, t.tens[2]),
            (1, ""),
        ] {
            let digit = here / unit % 10;
            if digit == 0 {
                gap = true;
                continue;
            }
            if gap && t.gaps && !out.is_empty() {
                out.push_str(t.digits[0]);
            }
            gap = false;
            let is_silent = digit == 1
                && match t.ones {
                    Ones::Kept => false,
                    Ones::First => unit == 10 && here < 20,
                    Ones::Silent => unit > 1,
                };
            if !is_silent {
                out.push_str(t.digits[digit as usize]);
            }
            out.push_str(label);
        }
        out.push_str(group);
        // Those at the end of a group are not said.
        gap = false;
    }
    Some(out)
}

const ETHIOPIC: &str = "ethiopic-numeric";
/// Ethiopic numbers are said two digits at a time. A hundred stands after each
/// other pair and ten thousand after those between them, and a pair that is
/// only a one is left out before them. There is no zero.
fn ethiopic(value: u32) -> Option<String> {
    const ONES: [char; 9] = ['፩', '፪', '፫', '፬', '፭', '፮', '፯', '፰', '፱'];
    const TENS: [char; 9] = ['፲', '፳', '፴', '፵', '፶', '፷', '፸', '፹', '፺'];
    if value == 0 {
        return None;
    }
    let mut pairs = Vec::new();
    let mut left = value;
    while left > 0 {
        pairs.push(left % 100);
        left /= 100;
    }
    let mut out = String::new();
    let first = pairs.len() - 1;
    for (i, &pair) in pairs.iter().enumerate().rev() {
        let is_hundreds = i % 2 == 1;
        let is_unsaid = pair == 0 || pair == 1 && i > 0 && (is_hundreds || i == first);
        if !is_unsaid {
            let digit = |all: [char; 9], d: u32| all.get((d as usize).wrapping_sub(1)).copied();
            out.extend(digit(TENS, pair / 10));
            out.extend(digit(ONES, pair % 10));
        }
        if is_hundreds && pair != 0 {
            out.push('፻');
        }
        if !is_hundreds && i > 0 {
            out.push('፼');
        }
    }
    Some(out)
}

const NKO: &str = "nko-ordinal";
/// First, second and so on in N'Ko: the number with a dot over it if it ends
/// with a one, and else with a dot under it.
fn nko(value: u32) -> String {
    let digits = value.to_string();
    let dot = if digits.ends_with('1') {
        '\u{307}'
    } else {
        '\u{323}'
    };
    let digit = |d: char| char::from_u32(0x7c0 + d.to_digit(10)?);
    digits.chars().filter_map(digit).chain([dot]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_are(name: &str, wants: &[(u32, &str)]) {
        for (value, want) in wants {
            assert_eq!(say(name, *value).as_deref(), Some(*want), "{name} {value}");
        }
    }
    #[test]
    fn chinese_says_once_that_places_are_empty() {
        all_are(
            "simp-chinese-informal",
            &[
                (0, "零"),
                (10, "十"),
                (110, "一百一十"),
                (1010, "一千零一十"),
                (6001, "六千零一"),
                (10_010, "一万零十"),
                (100_100_000, "一亿零十万"),
                (110_000_000, "一亿一千万"),
                (1_000_000_000, "十亿"),
                (10_001_001, "一千万一千零一"),
            ],
        );
        all_are(
            "trad-chinese-formal",
            &[
                (10, "壹拾"),
                (12_345, "壹萬貳仟參佰肆拾伍"),
                (100_000_001, "壹億零壹"),
            ],
        );
        assert_eq!(around("cjk-ideographic"), Some(("負", "、")));
    }
    #[test]
    fn japanese_keeps_only_the_ones_it_needs() {
        all_are(
            "japanese-informal",
            &[
                (0, "〇"),
                (1111, "千百十一"),
                (11_000, "一万千"),
                (100_100_000, "一億十万"),
            ],
        );
        all_are(
            "japanese-formal",
            &[(6001, "六阡壱"), (100_020_003, "壱億弐萬参")],
        );
    }
    #[test]
    fn korean_parts_the_groups_of_a_number() {
        all_are(
            "korean-hangul-formal",
            &[(0, "영"), (101, "일백일"), (12_345, "일만 이천삼백사십오")],
        );
        all_are(
            "korean-hanja-informal",
            &[(10_001, "萬 一"), (100_100_000, "一億 十萬")],
        );
        all_are(
            "korean-hanja-formal",
            &[(2_147_483_648, "貳拾壹億 四仟七百四拾八萬 參仟六百四拾八")],
        );
    }
    #[test]
    fn ethiopic_leaves_out_a_one_before_a_hundred() {
        all_are(
            "ethiopic-numeric",
            &[
                (1, "፩"),
                (100, "፻"),
                (101, "፻፩"),
                (540, "፭፻፵"),
                (1000, "፲፻"),
                (10_000, "፼"),
                (1_000_001, "፻፼፩"),
                (78_010_092, "፸፰፻፩፼፺፪"),
            ],
        );
        assert_eq!(say("ethiopic-numeric", 0), None);
        assert_eq!(say("decimal", 1), None);
        assert_eq!(say("nko-ordinal", 21).as_deref(), Some("߂߁\u{307}"));
        assert_eq!(say("nko-ordinal", 10).as_deref(), Some("߁߀\u{323}"));
    }
}
