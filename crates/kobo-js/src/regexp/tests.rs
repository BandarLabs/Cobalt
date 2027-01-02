//! What the language says about patterns, one sentence at a time.
//!
//! `corpus.txt` holds random patterns with the answers another implementation
//! gave. Two tests read the official suite when `TEST262` names a checkout of
//! it, and pass without looking when it does not.

use super::*;
use crate::atom::JsStr;

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn flags(text: &str) -> Flags {
    Flags::parse(View::Latin1(text.as_bytes())).expect("good flags")
}

type Found = Option<Vec<Option<(usize, usize)>>>;

fn find(pattern: &[u16], options: &str, input: View<'_>, start: usize) -> Found {
    let options = flags(options);
    let program = compile(View::Wide(pattern), options).expect("good pattern");
    let mut scratch = Scratch::default();
    let found = exec(
        &program,
        input,
        start,
        options.sticky,
        &mut scratch,
        &mut || false,
    );
    if found != Ok(true) {
        assert_eq!(found, Ok(false));
        return None;
    }
    assert_eq!(scratch.caps.len(), program.captures * 2);
    let pair = |c: &[u32]| {
        assert_eq!(c[0] == u32::MAX, c[1] == u32::MAX, "half a group");
        (c[0] != u32::MAX).then_some((c[0] as usize, c[1] as usize))
    };
    Some(scratch.caps.chunks(2).map(pair).collect())
}

/// The matched text of every group, `None` for no match, and `-` for a group
/// that took no part. Text of both widths has to give the same.
fn groups(pattern: &str, options: &str, input: &str) -> Option<Vec<String>> {
    let wide = units(input);
    let found = find(&units(pattern), options, View::Wide(&wide), 0);
    if let JsStr::Latin1(narrow) = JsStr::from_units(&wide) {
        assert_eq!(
            found,
            find(&units(pattern), options, View::Latin1(&narrow), 0)
        );
    }
    let text = |group: Option<(usize, usize)>| match group {
        Some((from, to)) => String::from_utf16_lossy(&wide[from..to]),
        None => "-".to_owned(),
    };
    Some(found?.into_iter().map(text).collect())
}

#[track_caller]
fn matches(pattern: &str, options: &str, input: &str, expected: &[&str]) {
    let found = groups(pattern, options, input);
    let found = found
        .as_ref()
        .map(|all| all.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(
        found.as_deref(),
        Some(expected),
        "/{pattern}/{options} on {input:?}"
    );
}

#[track_caller]
fn fails(pattern: &str, options: &str, input: &str) {
    assert_eq!(
        groups(pattern, options, input),
        None,
        "/{pattern}/{options} on {input:?}"
    );
}

#[track_caller]
fn accepted(options: &str, patterns: &[&str]) {
    for pattern in patterns {
        let result = check(
            View::Wide(&units(pattern)),
            View::Latin1(options.as_bytes()),
        );
        assert_eq!(result, Ok(()), "/{pattern}/{options}");
    }
}

#[track_caller]
fn refused(options: &str, patterns: &[&str]) {
    for pattern in patterns {
        let result = check(
            View::Wide(&units(pattern)),
            View::Latin1(options.as_bytes()),
        );
        assert!(result.is_err(), "/{pattern}/{options} was accepted");
    }
}

#[test]
fn flags_are_letters_used_once_and_only_one_unicode_mode() {
    assert_eq!(Flags::parse(View::Latin1(b"")), Some(Flags::default()));
    let all = Flags::parse(View::Latin1(b"dgimsuy")).expect("good flags");
    assert!(all.has_indices && all.global && all.ignore_case && all.multiline);
    assert!(all.dot_all && all.unicode && all.sticky && !all.unicode_sets);
    for bad in ["gg", "uv", "vu", "x", "G", "g ", "vv"] {
        assert_eq!(Flags::parse(View::Latin1(bad.as_bytes())), None, "{bad}");
    }
    assert_eq!(Flags::parse(View::Wide(&[0x131])), None);
}

#[test]
fn messages_name_the_pattern_and_the_reason() {
    let message = check(View::Latin1(b"a("), View::Latin1(b"")).unwrap_err();
    assert_eq!(
        message,
        "Invalid regular expression: /a(/: Unterminated group"
    );
    assert!(check(View::Latin1(b"a"), View::Latin1(b"gg"))
        .unwrap_err()
        .contains("'gg'"));
}

#[test]
fn alternatives_are_tried_in_order() {
    matches("a|ab", "", "abc", &["a"]);
    matches(
        "((a)|(ab))((c)|(bc))",
        "",
        "abc",
        &["abc", "a", "a", "-", "bc", "-", "bc"],
    );
    matches("(?:|a)b", "", "ab", &["ab"]);
    matches(
        "one|two|three|four|(five)",
        "",
        "six five",
        &["five", "five"],
    );
}

#[test]
fn quantifiers_take_as_much_or_as_little_as_they_can() {
    matches("a[a-z]{2,4}", "", "abcdefghi", &["abcde"]);
    matches("a[a-z]{2,4}?", "", "abcdefghi", &["abc"]);
    matches("(aa|aabaac|ba|b|c)*", "", "aabaac", &["aaba", "ba"]);
    matches("(a+)(b*)(c?)", "", "aabcc", &["aabc", "aa", "b", "c"]);
    matches("<(.+?)>", "", "<a><b>", &["<a>", "a"]);
    matches("<(.+)>", "", "<a><b>", &["<a><b>", "a><b"]);
    matches("(?:ab){2}", "", "abababab", &["abab"]);
    matches("(?:ab){2,}?c", "", "abababc", &["abababc"]);
    matches("(?:ab){0}c", "", "abc", &["c"]);
    matches("x{0,0}(y{0})", "", "xy", &["", ""]);
    fails("(?:ab){3}", "", "abab");
}

#[test]
fn groups_inside_a_loop_are_cleared_every_round() {
    matches(
        "(z)((a+)?(b+)?(c))*",
        "",
        "zaacbbbcac",
        &["zaacbbbcac", "z", "ac", "a", "-", "c"],
    );
    matches("(?:(a)|b)*", "", "ab", &["ab", "-"]);
    matches("(?:(a)|(b)|(c)){3}", "", "abc", &["abc", "-", "-", "c"]);
    matches("(?:(a)|b){2,3}?$", "", "aab", &["aab", "-"]);
}

#[test]
fn a_round_that_consumes_nothing_ends_the_loop() {
    matches("(a*)*", "", "b", &["", "-"]);
    matches("(?:a*?)*b", "", "aab", &["aab"]);
    matches("(a*)+", "", "b", &["", ""]);
    matches("(?:a?)*?$", "", "aa", &["aa"]);
    matches("(?=(a))*", "", "a", &["", "-"]);
    matches("(?=(a)){1,}", "", "a", &["", "a"]);
    matches("(?:a|()){3,5}b", "", "aab", &["aab", ""]);
    matches("(|a)*", "", "aaa", &["aaa", "a"]);
    matches("(|a)+", "", "aaa", &["aaa", "a"]);
}

#[test]
fn huge_bounds_behave_like_the_numbers_they_are() {
    matches("a{0,99999999999999999999}", "", "aaa", &["aaa"]);
    matches("(?:ab){1,18446744073709551617}", "", "abab", &["abab"]);
    fails("a{4294967296}", "", "aaa");
    fails("(?:ab){9007199254740991}", "", "abab");
    refused("", &["a{18446744073709551617,18446744073709551616}"]);
    accepted("", &["a{0018446744073709551616,18446744073709551617}"]);
    matches("(?:){999999999}(?:^){5,}a", "", "a", &["a"]);
}

#[test]
fn looking_ahead_keeps_groups_but_no_second_chances() {
    matches("(?=(a+))", "", "baaabac", &["", "aaa"]);
    matches("(?=(a+))a*b\\1", "", "baaabac", &["aba", "a"]);
    matches(
        "(.*?)a(?!(a+)b\\2c)\\2(.*)",
        "",
        "baaabaac",
        &["baaabaac", "ba", "-", "abaac"],
    );
    matches("(?!(?!(a)))a", "", "a", &["a", "-"]);
    matches("(?=(a|ab))\\1c|ab", "", "abc", &["ab", "-"]);
    matches("foo(?=bar)", "", "foobaz foobar", &["foo"]);
    matches("foo(?!bar)", "", "foobar foobaz", &["foo"]);
}

#[test]
fn looking_behind_reads_right_to_left() {
    matches("(?<=(\\d+)(\\d+))$", "", "1053", &["", "1", "053"]);
    matches("(?<=\\1(\\d))x", "", "77x", &["x", "7"]);
    matches("(?<=(\\d)\\1)x", "", "77x", &["x", "7"]);
    matches("(?<=\\$)\\d+", "", "7 $42", &["42"]);
    matches("(?<!\\$)\\b\\d+", "", "$42 7", &["7"]);
    matches("(?<=a(?=([^a]{2})d)\\w{3})\\w", "", "abcdefg", &["e", "bc"]);
    matches("(?<=(?:ab|c)+)d", "", "abcd", &["d"]);
    matches("(?<=^(\\w+?))f", "", "abcdef", &["f", "abcde"]);
    matches("(?<=(\\w){3})f", "", "abcdef", &["f", "c"]);
    matches("(?<=(b|bb)*)c", "", "abbbc", &["c", "b"]);
    matches("(?<=[a-c]{2})d", "", "abcd", &["d"]);
    fails("(?<=[a-c]{4})d", "", "abcd");
    matches("(?<=😀)x", "u", "😀x", &["x"]);
}

#[test]
fn back_references_to_nothing_match_nothing() {
    matches("\\1(a)", "", "aa", &["a", "a"]);
    matches("(?:(b)|a)\\1c", "", "ac", &["ac", "-"]);
    matches("(a\\1)", "", "aa", &["a", "a"]);
    matches("(?:(a)|\\1b)*", "", "ab", &["ab", "-"]);
    matches("(\\w+)\\s\\1", "", "hello hello", &["hello hello", "hello"]);
    matches(
        "(?<year>\\d{4})-\\k<year>",
        "",
        "1999-2000-2000",
        &["2000-2000", "2000"],
    );
    matches("\\k<x>(?<x>a)", "", "a", &["a", "a"]);
}

#[test]
fn names_may_repeat_only_in_different_alternatives() {
    accepted(
        "",
        &[
            "(?<x>a)|(?<x>b)",
            "(?:(?<x>a)|(?<x>b))\\k<x>",
            "((?<x>a)|b)|(?<x>c)",
        ],
    );
    refused(
        "",
        &[
            "(?<x>a)(?<x>b)",
            "(?<x>a)|(?<x>b)(?<x>c)",
            "(?<x>a(?<x>b))",
            "(?:(?<x>a)|b)(?<x>c)",
        ],
    );
    refused("", &["(?<x>a|(?<x>b))"]);
    matches(
        "(?:(?:(?<x>a)|(?<x>b))\\k<x>){2}",
        "",
        "aabb",
        &["aabb", "-", "b"],
    );
    let program = compile(
        View::Latin1(b"(?<b>.)|(?<a>.)(.)|(?<b>.)"),
        Flags::default(),
    )
    .expect("good");
    let names: Vec<_> = program
        .names
        .iter()
        .map(|n| (n.0.view().to_string_lossy(), &n.1[..]))
        .collect();
    assert_eq!(
        names,
        [("b".to_owned(), &[1, 4][..]), ("a".to_owned(), &[2][..])]
    );
    assert_eq!(program.captures, 5);
}

#[test]
fn names_are_identifiers_with_or_without_escapes() {
    accepted(
        "",
        &[
            "(?<$>a)",
            "(?<_\\u200C>a)",
            "(?<π>a)",
            "(?<\\u{03C0}>a)",
            "(?<𝒜>.)",
            "(?<\\ud835\\udc9c>.)",
        ],
    );
    accepted(
        "u",
        &["(?<𝒜.>.)".replace('.', "").as_str(), "(?<a\\u{104A4}>.)"],
    );
    for options in ["", "u"] {
        refused(
            options,
            &[
                "(?<>a)",
                "(?<1a>a)",
                "(?<a",
                "(?<a.>a)",
                "(?<❤>a)",
                "(?<\\ud835>.)",
                "(?<a\\>.)",
            ],
        );
        refused(
            options,
            &[
                "(?<a>.)\\k",
                "(?<a>.)\\k<",
                "(?<a>.)\\k<b>",
                "(?<a>.)\\k<a",
                "(?<a>.)[\\k]",
            ],
        );
    }
    let program = compile(
        View::Latin1(b"(?<\\u{61}\\u0062>.)\\k<ab>"),
        Flags::default(),
    )
    .expect("good");
    assert_eq!(program.names[0].0.view().to_string_lossy(), "ab");
}

#[test]
fn without_any_name_the_letter_k_is_just_escaped() {
    matches("\\k<a>", "", "k<a>", &["k<a>"]);
    matches("[\\k]", "", "k", &["k"]);
    refused("u", &["\\k<a>", "\\k"]);
}

#[test]
fn anchors_and_boundaries_consume_nothing() {
    matches("^b$", "m", "a\nb\nc", &["b"]);
    fails("^b$", "", "a\nb\nc");
    matches("$\\n^", "m", "a\n\u{2028}", &["\n"]);
    matches("\\bfoo\\b", "", "afoo foob foo", &["foo"]);
    matches("\\Boo\\B", "", "oo foob", &["oo"]);
    matches("(?:^|x)a", "", "bxa", &["xa"]);
    let text = units("ab\nab");
    assert_eq!(find(&units("^a"), "", View::Wide(&text), 1), None);
    assert_eq!(
        find(&units("^a"), "m", View::Wide(&text), 1),
        Some(vec![Some((3, 4))])
    );
    assert_eq!(
        find(&units("$"), "", View::Wide(&text), 5),
        Some(vec![Some((5, 5))])
    );
    assert_eq!(find(&units("$"), "", View::Wide(&text), 6), None);
}

#[test]
fn a_sticky_search_only_looks_where_it_starts() {
    let text = units("aab");
    assert_eq!(find(&units("b"), "y", View::Wide(&text), 0), None);
    assert_eq!(
        find(&units("b"), "y", View::Wide(&text), 2),
        Some(vec![Some((2, 3))])
    );
    assert_eq!(find(&units("^a"), "y", View::Wide(&text), 1), None);
}

#[test]
fn a_start_inside_a_pair_means_the_whole_pair() {
    let text = [0x61, 0xD83D, 0xDE00, 0x62];
    for options in ["u", "uy", "v"] {
        assert_eq!(
            find(&units("."), options, View::Wide(&text), 2),
            Some(vec![Some((1, 3))])
        );
        assert_eq!(
            find(&units("(?:)"), options, View::Wide(&text), 2),
            Some(vec![Some((1, 1))])
        );
    }
    assert_eq!(
        find(&[0xDE00], "", View::Wide(&text), 0),
        Some(vec![Some((2, 3))])
    );
    assert_eq!(find(&[0xDE00], "u", View::Wide(&text), 0), None);
    assert_eq!(find(&units("\\ud83d"), "u", View::Wide(&text), 0), None);
    assert_eq!(
        find(&units("\\ud83d"), "u", View::Wide(&[0xD83D, 0x61]), 0),
        Some(vec![Some((0, 1))])
    );
    assert_eq!(
        find(&units("[^a]\\B"), "u", View::Wide(&[0xD83D, 0xDE00]), 0),
        Some(vec![Some((0, 2))])
    );
}

#[test]
fn a_lone_surrogate_group_does_not_match_half_a_pair() {
    let text = [0xD83D, 0x78, 0xD83D, 0xDE00];
    assert_eq!(find(&units("(.)x\\1"), "su", View::Wide(&text), 0), None);
    assert!(find(&units("(.)x\\1"), "s", View::Wide(&text), 0).is_some());
}

#[test]
fn astral_characters_count_once_with_the_unicode_flags() {
    matches("^.$", "u", "😀", &["😀"]);
    fails("^.$", "", "😀");
    matches("😀{2}", "u", "a😀😀", &["😀😀"]);
    matches("[😀-😂]+?x", "u", "😀😁x", &["😀😁x"]);
    matches("^[^x]$", "u", "😀", &["😀"]);
    matches("\\u{1F600}", "u", "😀", &["😀"]);
    matches("\\ud83d\\ude00", "u", "😀", &["😀"]);
    matches("u{3}", "", "uuu", &["uuu"]);
    matches("\\u{3}", "", "uuu", &["uuu"]);
    matches(".*(.)x", "u", "a😀x", &["a😀x", "😀"]);
}

#[test]
fn case_is_ignored_by_uppercase_or_by_folding() {
    matches("straße", "i", "STRAßE", &["STRAßE"]);
    fails("\\u212a", "i", "k");
    matches("\\u212a", "iu", "k", &["k"]);
    fails("ſ", "i", "s");
    matches("ſ", "iu", "S", &["S"]);
    matches("[^x]", "iu", "ſ", &["ſ"]);
    matches("σ+", "i", "ΣΣςσ", &["ΣΣςσ"]);
    fails("ß", "i", "ẞ");
    matches("ß", "iu", "ẞ", &["ẞ"]);
    matches("𐐀", "iu", "𐐨", &["𐐨"]);
    fails("𐐀", "i", "𐐨");
    matches("(σ)x\\1", "i", "σxς", &["σxς", "σ"]);
    matches("[^x]", "i", "Xy", &["y"]);
    matches("ÿ", "i", "Ÿ", &["Ÿ"]);
    matches("µ", "i", "Μ", &["Μ"]);
    fails("İ", "iu", "i");
    // A pair only Unicode 17 knows.
    matches("\\u{16EA0}", "iu", "\u{16EBB}", &["\u{16EBB}"]);
}

#[test]
fn word_characters_grow_only_with_both_flags() {
    matches("\\w", "iu", "ſ", &["ſ"]);
    fails("\\w", "i", "ſ");
    fails("\\W", "iu", "ſ");
    fails("[^\\W]x", "u", "ſx");
    matches("[^\\W]", "iu", "ſ", &["ſ"]);
    matches("\\bſ", "iu", " ſ", &["ſ"]);
    fails("\\bſ", "i", " ſ");
    fails("\\W", "iu", "S");
    matches("(?i:\\b)ſ", "u", " ſ", &["ſ"]);
}

#[test]
fn modifiers_hold_inside_their_group_only() {
    matches("a(?i:b)c", "", "aBc", &["aBc"]);
    fails("a(?i:b)c", "", "aBC");
    matches("(?-i:a)b", "i", "aB", &["aB"]);
    fails("(?-i:a)b", "i", "AB");
    matches("(?s:.)", "", "\n", &["\n"]);
    fails("(?-s:.)", "s", "\n");
    matches("(?m:^)b", "", "a\nb", &["b"]);
    matches("(?i-s:a.)", "s", "\nAb", &["Ab"]);
    matches("(?i-:a)", "", "A", &["A"]);
    matches("(?i:a(?-i:b))", "", "Ab", &["Ab"]);
    matches("(?i:[^a])", "", "Ab", &["b"]);
    for options in ["", "u"] {
        refused(
            options,
            &[
                "(?-:a)",
                "(?ii:a)",
                "(?i-i:a)",
                "(?g:a)",
                "(?i",
                "(?i)a",
                "(?i--s:a)",
                "(?I:a)",
            ],
        );
        accepted(options, &["(?ims:a)", "(?-ims:a)", "(?im-s:a)", "(?s-:a)"]);
    }
}

#[test]
fn old_patterns_get_away_with_loose_syntax() {
    matches("]{}", "", "]{}", &["]{}"]);
    matches("a{,2}", "", "a{,2}", &["a{,2}"]);
    matches("a{2", "", "a{2", &["a{2"]);
    matches("x{1}{", "", "x{", &["x{"]);
    matches("\\a\\-\\_", "", "a-_", &["a-_"]);
    matches("\\c", "", "\\c", &["\\c"]);
    matches("\\c1", "", "\\c1", &["\\c1"]);
    matches("[\\c1]", "", "\u{11}", &["\u{11}"]);
    matches("[\\c_]", "", "\u{1f}", &["\u{1f}"]);
    matches("[\\c*]+", "", "\\c*", &["\\c*"]);
    matches("\\cJ", "", "\n", &["\n"]);
    matches("\\x4\\u00zz", "", "x4u00zz", &["x4u00zz"]);
    matches("(?=a)*a", "", "a", &["a"]);
    matches("(?!b){2}a", "", "a", &["a"]);
    matches("[\\w-a]+", "", "x-a", &["x-a"]);
    matches("[a-\\d]+", "", "a-1", &["a-1"]);
    matches("[--0]", "", ".", &["."]);
    refused(
        "",
        &[
            "a**",
            "*",
            "{1}",
            "a|{1,2}",
            "^*",
            "\\b+",
            "(?<=a)*",
            "(?<!a){2}",
            "a{2,1}",
            "x{1}{1}",
        ],
    );
    refused(
        "",
        &[
            "(", ")", "(?a)", "(?", "[", "[a", "[b-a]", "\\", "a\\", "[\\", "(?:",
        ],
    );
}

#[test]
fn old_octal_escapes_yield_to_groups_that_exist() {
    matches("\\101", "", "A", &["A"]);
    matches("\\08", "", "\u{0}8", &["\u{0}8"]);
    matches("\\8\\9", "", "89", &["89"]);
    matches("\\400", "", " 0", &[" 0"]);
    matches("[\\1\\101]+", "", "\u{1}A", &["\u{1}A"]);
    matches("(a)\\1", "", "aa", &["aa", "a"]);
    matches("(a)\\2", "", "a\u{2}", &["a\u{2}", "a"]);
    matches("\\2(a)(b)", "", "ab", &["ab", "a", "b"]);
    matches("[(]\\1", "", "(\u{1}", &["(\u{1}"]);
    matches("(a)\\11", "", "a\t", &["a\t", "a"]);
}

#[test]
fn the_unicode_flags_refuse_what_the_old_mode_forgives() {
    for options in ["u", "v"] {
        refused(
            options,
            &[
                "]",
                "{",
                "}",
                "a{",
                "a{1",
                "\\a",
                "\\-",
                "\\c",
                "\\c1",
                "\\x4",
                "\\u00",
                "\\u{110000}",
            ],
        );
        refused(
            options,
            &[
                "\\1", "\\01", "\\00", "\\8", "(a)\\2", "(?=a)*", "(?!a){1}", "\\u{", "\\u{}",
                "\\u{1", "\\_",
            ],
        );
        refused(
            options,
            &[
                "\\p",
                "\\p{",
                "\\p{}",
                "\\pL",
                "\\p{l}",
                "\\p{Foo}",
                "\\p{sc}",
                "\\p{sc=}",
                "\\p{gc=Han}",
            ],
        );
        accepted(
            options,
            &[
                "\\0",
                "\\/",
                "\\^\\$",
                "\\cA",
                "\\2(a)(b)",
                "\\u{0000061}",
                "a{1}",
                "[\\-]",
                "(?<=a)b",
            ],
        );
    }
    refused(
        "u",
        &[
            "[\\d-a]",
            "[a-\\d]",
            "[\\c]",
            "[\\c1]",
            "[\\1]",
            "[b-a]",
            "\\p{RGI_Emoji}",
            "[\\B]",
        ],
    );
    accepted("u", &["[-a]", "[a-]", "[(]", "[&&]"]);
    matches("[\\b\\-]+", "u", "\u{8}-", &["\u{8}-"]);
}

#[test]
fn property_names_are_spelled_exactly() {
    let good = [
        "L",
        "Letter",
        "gc=Lu",
        "General_Category=Uppercase_Letter",
        "sc=Grek",
        "Script=Greek",
        "scx=Zinh",
    ];
    let good = good.iter().chain(&[
        "Alphabetic",
        "Alpha",
        "Any",
        "ASCII",
        "White_Space",
        "space",
        "scx=Zzzz",
    ]);
    for name in good {
        accepted(
            "u",
            &[&format!("\\p{{{name}}}"), &format!("[^\\P{{{name}}}]")],
        );
    }
    let bad = [
        "letter",
        "lu",
        "Script=greek",
        "script=Greek",
        " L",
        "Is_L",
        "InGreek",
        "Greek",
        "ASCII=Y",
        "Block=Thai",
    ];
    for name in bad.iter().chain(&[
        "Line_Break",
        "Other_Alphabetic",
        "Hyphen",
        "^L",
        "L,Letter",
        "gc=L Lu",
    ]) {
        refused("u", &[&format!("\\p{{{name}}}"), &format!("\\P{{{name}}}")]);
    }
}

#[test]
fn properties_know_the_newest_characters() {
    matches("\\p{Script=Sidetic}", "u", "\u{10940}", &["\u{10940}"]);
    matches("\\p{Lu}", "u", "\u{A7CE}", &["\u{A7CE}"]);
    matches("\\P{Assigned}", "u", "a\u{378}", &["\u{378}"]);
    matches("^\\p{Lu}\\p{Ll}+$", "u", "Élan", &["Élan"]);
    matches("\\p{Lu}", "iu", "a", &["a"]);
    matches("[^\\P{Lowercase_Letter}]", "u", "Ab", &["b"]);
    matches("\\P{Lu}", "iu", "A", &["A"]);
    fails("\\P{Lu}", "iv", "A");
    assert!(find(&units("\\p{Cs}"), "u", View::Wide(&[0x61, 0xD800]), 0).is_some());
}

#[test]
fn set_notation_combines_classes() {
    matches("[\\p{L}--[a-z]]", "v", "abC", &["C"]);
    matches("[[a-z]&&[aeiou]]+", "v", "xyzaeb", &["ae"]);
    matches("[\\w--\\d--_]+", "v", "1_ab", &["ab"]);
    matches("[^[a-z]&&[aeiou]]", "v", "ab", &["b"]);
    matches("[a-c[x-z]\\d]+", "v", "_az1", &["az1"]);
    matches("[]|x", "v", "x", &["x"]);
    matches("[^]", "v", "\n", &["\n"]);
    matches("[\\&\\-\\!]+", "v", "&-!", &["&-!"]);
    refused(
        "v",
        &[
            "[(]",
            "[)]",
            "[{]",
            "[/]",
            "[|]",
            "[a-]",
            "[-a]",
            "[a&&&b]",
            "[a&&b--c]",
            "[a--b&&c]",
        ],
    );
    refused(
        "v",
        &[
            "[a-z&&b]", "[ab--c]", "[a--b-c]", "[&&a]", "[a&&]", "[a--]", "[!!]", "[a**]", "[``]",
            "[\\_]", "[[",
        ],
    );
    accepted(
        "v",
        &[
            "[&]",
            "[!]",
            "[a&b]",
            "[\\q{}]",
            "[[a-z]--b]",
            "[\\p{L}&&\\p{ASCII}&&[a-c]]",
            "[^\\d]",
        ],
    );
}

#[test]
fn set_notation_ignores_case_in_every_part() {
    matches("[^\\P{Lowercase}]", "iv", "A", &["A"]);
    fails("[[a-z]--k]", "iv", "\u{212A}");
    matches("[[a-z]&&K]", "iv", "k", &["k"]);
    matches("[\\q{KM}--\\q{km}]|x", "iv", "kmx", &["x"]);
    matches("[\\q{Ab|c}]", "iv", "aB", &["aB"]);
}

#[test]
fn strings_in_a_class_go_longest_first() {
    matches("[\\q{a|abc|ab}]", "v", "abcd", &["abc"]);
    matches("[\\q{a|abc|ab}]d|ab", "v", "abd", &["abd"]);
    matches("[x\\q{|yz}]", "v", "yz", &["yz"]);
    matches("a[x\\q{}]b", "v", "ab", &["ab"]);
    matches("(?<=[\\q{ab|b|cab}])x", "v", "cabx", &["x"]);
    matches("[\\q{ab|cd}--\\q{ab}]+", "v", "abcdcd", &["cdcd"]);
    matches("[[\\q{ab|c}d]&&[\\q{ab}cd]]+", "v", "abcd", &["abcd"]);
    refused(
        "v",
        &[
            "[^\\q{ab}]",
            "[^\\q{}]",
            "[^\\p{RGI_Emoji}]",
            "\\P{RGI_Emoji}",
            "[^[\\q{ab}]]",
            "\\q{a}",
            "[\\q]",
        ],
    );
    refused("v", &["[^[\\q{ab}]--a]", "[^\\q{ab}&&\\q{cd}]", "[\\q{a]"]);
    accepted(
        "v",
        &["[^\\q{a}]", "[^a&&\\q{ab}]", "[^a--\\q{ab}]", "[^\\q{a|b}]"],
    );
}

#[test]
fn emoji_properties_match_whole_emoji() {
    matches("^\\p{RGI_Emoji}$", "v", "👨🏽‍🚀", &["👨🏽‍🚀"]);
    matches("^\\p{RGI_Emoji}{4}$", "v", "🇳🇵❤️4️⃣🏴󠁧󠁢󠁷󠁬󠁳󠁿", &["🇳🇵❤️4️⃣🏴󠁧󠁢󠁷󠁬󠁳󠁿"]);
    fails("^\\p{RGI_Emoji}$", "v", "❤");
    matches(
        "[\\p{RGI_Emoji_Flag_Sequence}--\\q{🇳🇵}]",
        "v",
        "🇳🇵x🇫🇷",
        &["🇫🇷"],
    );
    matches("\\p{Emoji_Keycap_Sequence}", "v", "1#️⃣", &["#️⃣"]);
}

#[test]
fn dots_and_spaces_mean_what_the_language_lists() {
    matches(".+", "", "ab\u{85}c\u{2028}d", &["ab\u{85}c"]);
    matches(".+", "s", "a\nb\u{2029}", &["a\nb\u{2029}"]);
    matches(
        "\\s+",
        "",
        "x\u{b}\u{a0}\u{feff}\u{1680}\u{2029}\u{3000}y",
        &["\u{b}\u{a0}\u{feff}\u{1680}\u{2029}\u{3000}"],
    );
    fails("\\s", "", "\u{180e}\u{200b}\u{85}");
    fails("\\d", "u", "٣");
}

#[test]
fn repeated_characters_capture_only_the_last_one_on_long_text() {
    let text = "a".repeat(750_000) + "z";
    matches("^([a-z])+a+z$", "", &text, &[&text, "a"]);
    matches("^([a-z])+z$", "", &text, &[&text, "a"]);
    for pattern in ["^([a-z])+$", "^([a-z])*$", "^([a-z])+?$"] {
        matches(pattern, "", &text, &[&text, "z"]);
    }
}

#[test]
fn a_run_can_give_back_its_capture_or_leave_it_unset() {
    matches("^([a-z])+cd$", "", "abcd", &["abcd", "b"]);
    matches("^([a-z])*?cd$", "", "abcd", &["abcd", "b"]);
    matches("^(a)*a$", "", "a", &["a", "-"]);
    matches("^(a)*?a$", "", "a", &["a", "-"]);
    matches(r"^([a-z])+\1$", "", "abb", &["abb", "b"]);
    matches("^(.)+.$", "u", "a🌿z", &["a🌿z", "🌿"]);
    matches("^([A-Z])+?$", "i", "aBc", &["aBc", "c"]);
    matches("^(?:(a)*b)+$", "", "aabb", &["aabb", "-"]);
}

#[test]
fn long_runs_give_back_only_what_has_to_follow() {
    let mut text = "x".repeat(100_000);
    fails("^x*y", "", &text);
    fails("x*?y", "y", &text);
    text.push_str("yxx");
    matches("^x*yx", "", &text, &[&text[..100_002]]);
    matches("(?:x|y)*yx", "", &text, &[&text[..100_002]]);
    matches("(?:[^z\\\\]|\\\\.)*x$", "", &text, &[&text]);
    matches("(?:(x)|(y))*$", "", &text, &[&text, "x", "-"]);
}

#[test]
fn every_length_of_text_around_a_block_is_searched_to_its_end() {
    for len in 0..70 {
        for at in 0..len {
            let mut text = vec![b'a'; len];
            text[at] = b'q';
            let wide: Vec<u16> = text.iter().map(|&b| u16::from(b)).collect();
            let expected = Some(vec![Some((at, at + 1))]);
            for pattern in ["q", "[^a]", "[qrz]", "Q|\u{100}"] {
                let options = if pattern.len() > 1 { "i" } else { "" };
                assert_eq!(
                    find(&units(pattern), options, View::Latin1(&text), 0),
                    expected
                );
                assert_eq!(
                    find(&units(pattern), options, View::Wide(&wide), 0),
                    expected
                );
            }
            let run = find(&units("[^q]*"), "", View::Latin1(&text), 0);
            assert_eq!(run, Some(vec![Some((0, at))]));
            if at + 1 < len {
                assert_eq!(
                    find(&units("qa"), "", View::Latin1(&text), 0),
                    Some(vec![Some((at, at + 2))])
                );
                assert_eq!(
                    find(&units("QA"), "i", View::Wide(&wide), 0),
                    Some(vec![Some((at, at + 2))])
                );
            }
        }
    }
}

#[test]
fn a_search_that_takes_forever_can_be_stopped() {
    let program = compile(View::Latin1(b"(a+)+[b-d]"), Flags::default()).expect("good");
    let text = [b'a'; 60];
    let mut calls = 0;
    let mut tick = || {
        calls += 1;
        calls == 3
    };
    let found = exec(
        &program,
        View::Latin1(&text),
        0,
        false,
        &mut Scratch::default(),
        &mut tick,
    );
    assert_eq!(found, Err(Stop::Interrupted));
    // Without the unit every match needs, the answer is known at once.
    let program = compile(View::Latin1(b"(a+)+b"), Flags::default()).expect("good");
    let found = exec(
        &program,
        View::Latin1(&text),
        0,
        false,
        &mut Scratch::default(),
        &mut || false,
    );
    assert_eq!(found, Ok(false));
}

#[test]
fn the_stack_has_a_limit() {
    let program = compile(
        View::Latin1(b"(?:a|(a))*?(?:ab|(a)){1,}c"),
        Flags::default(),
    )
    .expect("good");
    let mut text = vec![b'a'; 12_000_000];
    text.push(b'c');
    let found = exec(
        &program,
        View::Latin1(&text),
        0,
        true,
        &mut Scratch::default(),
        &mut || false,
    );
    assert_eq!(found, Err(Stop::TooDeep));
}

#[test]
fn nesting_too_deep_is_an_error_and_not_a_crash() {
    for (open, close) in [("(", ")"), ("(?:a|", ")*"), ("(?=", ")"), ("(?<!a", ")")] {
        let nest = |n: usize| format!("{}a{}", open.repeat(n), close.repeat(n));
        compile(View::Wide(&units(&nest(200))), Flags::default()).expect("200 levels");
        refused("", &[&nest(100_000)]);
    }
    refused("v", &["[".repeat(100_000).as_str()]);
    refused("", &["(".repeat(100_000).as_str()]);
}

#[test]
fn a_scratch_serves_one_expression_after_another() {
    let mut scratch = Scratch::default();
    let mut run = |pattern: &str, text: &str| {
        let program = compile(View::Wide(&units(pattern)), Flags::default()).expect("good");
        exec(
            &program,
            View::Latin1(text.as_bytes()),
            0,
            false,
            &mut scratch,
            &mut || false,
        )
        .expect("an answer")
        .then(|| scratch.caps.clone())
    };
    assert_eq!(
        run("(a)(b)?(c)", "ac"),
        Some(vec![0, 2, 0, 1, u32::MAX, u32::MAX, 1, 2])
    );
    assert_eq!(run("x", "ac"), None);
    assert_eq!(run("c", "ac"), Some(vec![1, 2]));
    assert_eq!(
        run("(a)|(c)(d)|(c)", "xc"),
        Some([[1, 2], [u32::MAX; 2], [u32::MAX; 2], [u32::MAX; 2], [1, 2]].concat())
    );
}

/// Undoes the escapes of `corpus.txt`: a unit in hexadecimal between angle
/// brackets.
fn unescape(text: &str) -> Vec<u16> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        let end = at + rest[at..].find('>').expect("a closing bracket");
        out.extend(rest[..at].encode_utf16());
        out.push(u16::from_str_radix(&rest[at + 1..end], 16).expect("a unit"));
        rest = &rest[end + 1..];
    }
    out.extend(rest.encode_utf16());
    out
}

#[test]
fn random_patterns_give_the_answers_on_record() {
    for line in include_str!("corpus.txt").lines() {
        let [pattern, options, input, start, expected] = line.split('\t').collect::<Vec<_>>()[..]
        else {
            panic!("bad line {line}");
        };
        let (pattern, input) = (unescape(pattern), unescape(input));
        if expected == "error" {
            assert!(
                check(View::Wide(&pattern), View::Latin1(options.as_bytes())).is_err(),
                "{line}"
            );
            continue;
        }
        let start = start.parse().expect("a number");
        let show = |found: Found| match found {
            Some(all) => {
                let show = |g: Option<(usize, usize)>| {
                    g.map_or("-".to_owned(), |g| format!("{},{}", g.0, g.1))
                };
                all.into_iter().map(show).collect::<Vec<_>>().join(";")
            }
            None => "none".to_owned(),
        };
        assert_eq!(
            show(find(&pattern, options, View::Wide(&input), start)),
            expected,
            "{line}"
        );
        if let JsStr::Latin1(narrow) = JsStr::from_units(&input) {
            assert_eq!(
                show(find(&pattern, options, View::Latin1(&narrow), start)),
                expected,
                "{line}"
            );
        }
    }
}

/// The files of a directory of the official suite, with their text.
fn suite(directory: &str) -> Vec<(String, String)> {
    let Some(root) = std::env::var_os("TEST262") else {
        return Vec::new();
    };
    let directory = std::path::Path::new(&root).join("test").join(directory);
    let entries = std::fs::read_dir(directory).expect("a checkout of the suite");
    let paths = entries
        .map(|entry| entry.expect("an entry").path())
        .filter(|p| p.extension().is_some());
    paths
        .map(|p| {
            (
                p.display().to_string(),
                std::fs::read_to_string(&p).expect("text"),
            )
        })
        .collect()
}

#[test]
fn the_official_early_errors_are_reported() {
    for directory in [
        "language/literals/regexp",
        "language/literals/regexp/named-groups",
        "built-ins/RegExp/property-escapes",
    ] {
        for (path, text) in suite(directory) {
            // Those that never close the literal are for the tokenizer.
            let body = text.rsplit("---*/").next().unwrap_or_default();
            let literal = body
                .lines()
                .map(str::trim)
                .find(|line| line.starts_with('/') && !line.starts_with("//"));
            let Some((pattern, options)) =
                literal.and_then(|line| line[1..].trim_end_matches(';').rsplit_once('/'))
            else {
                continue;
            };
            if !text.contains("negative:")
                || !text.contains("SyntaxError")
                || pattern.ends_with('\\')
                || pattern.is_empty()
            {
                continue;
            }
            let result = check(View::Wide(&units(pattern)), View::Wide(&units(options)));
            let tokenizer = pattern.contains(['\u{2028}', '\u{2029}']) || matches!(pattern, "a");
            assert!(result.is_err() || tokenizer, "{path}: /{pattern}/{options}");
        }
    }
}

#[test]
fn the_official_property_tables_agree() {
    for (path, text) in suite("built-ins/RegExp/property-escapes/generated") {
        let table = text
            .split("const nonMatchSymbols")
            .next()
            .unwrap_or_default();
        let number =
            |text: &str| u32::from_str_radix(text.trim().trim_start_matches("0x"), 16).ok();
        let mut expected = Vec::new();
        for line in table.lines().map(|line| line.trim().trim_end_matches(',')) {
            if let Some((lo, hi)) = line
                .strip_prefix('[')
                .and_then(|l| l.strip_suffix(']')?.split_once(','))
            {
                expected.extend(number(lo).zip(number(hi)));
            } else if line.starts_with("0x") {
                expected.extend(number(line).map(|c| (c, c)));
            }
        }
        let expected = unicode::CodeSet::from_ranges(expected);
        for name in text
            .split("/^\\p{")
            .skip(1)
            .filter_map(|rest| rest.split('}').next())
        {
            let (key, value) = name
                .split_once('=')
                .map_or((name, None), |(k, v)| (k, Some(v)));
            let property =
                unicode::property(key, value, false).unwrap_or_else(|| panic!("{path}: {name}"));
            assert_eq!(*unicode::property_set(property), expected, "{path}: {name}");
        }
    }
}
