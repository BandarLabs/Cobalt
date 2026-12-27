//! How much memory pages take that are nothing but text, up to the most there
//! may be of it: each word on a line of its own, in cells, in boxes along the
//! lines, made by styles. The reader has 256 MB of addresses for a program, of
//! which the scripts of a page may have 64.

use crate::Settings;
use std::process::Command;

/// A page may not take more than this, in MB, when it has no scripts.
const MOST: usize = 160;

/// A name, what stands before the text, what is said again and again, and how
/// often.
type Case = (&'static str, &'static str, &'static str, usize);
const PAGES: &[Case] = &[
    ("novel", "<body style='font:17px serif'>", "", 0),
    ("letters", "<p>", "a ", 1_500_000),
    ("letters narrow", "<p style='width:9px'>", "a ", 1_500_000),
    ("letters pre", "<pre>", "a\n", 1_500_000),
    ("words narrow", "<p style='width:9px'>", "letters ", 640_000),
    ("words large", "<p style='font-size:90px'>", "letters ", 640_000),
    ("one word", "<p>", "nm", 1_500_000),
    ("one word broken", "<p style='word-break:break-all;width:9px'>", "nm", 1_500_000),
    ("one word narrow", "<p style='overflow-wrap:anywhere;width:9px'>", "nm", 1_500_000),
    ("ideographs", "<meta charset=utf8><p>", "\u{4e00}\u{4e8c}", 800_000),
    ("ideographs narrow", "<meta charset=utf8><p style='width:9px'>", "\u{4e00}", 1_600_000),
    ("leftward", "<meta charset=utf8><p dir=rtl>", "\u{5d0}\u{5d1} ", 750_000),
    ("leftward narrow", "<meta charset=utf8><p dir=rtl style='width:9px'>", "\u{5d0} ", 750_000),
    ("mixed ways", "<meta charset=utf8><p>", "\u{5d0} a ", 750_000),
    ("spread", "<p style='text-align:justify;letter-spacing:1px'>", "a bc ", 750_000),
    ("underlined", "<p style='width:9px'><u style='text-decoration:underline line-through red'>", "a ", 1_000_000),
    ("shadows", "<p style='width:9px;text-shadow:1px 1px red,2px 2px blue,3px 3px green'>", "a ", 1_000_000),
    ("link", "<p style='width:9px'><a href=x>", "a ", 1_000_000),
    ("vertical", "<p style='writing-mode:vertical-rl;height:9px'>", "a ", 1_000_000),
    ("clamp", "<p style='width:9px;overflow:hidden;text-overflow:ellipsis'>", "a ", 1_000_000),
    ("see through", "<p style='width:9px;background:linear-gradient(red,blue);background-clip:text;color:transparent'>", "a ", 1_000_000),
    ("columns", "<p style='columns:9px'>", "a ", 1_000_000),
    ("flex", "<div style='display:flex;width:9px'>", "a ", 1_000_000),
    ("field", "<textarea style='width:9px'>", "a ", 1_000_000),
    ("cell", "<table><td width=1>", "a ", 1_000_000),
    ("cells", "<table>", "<tr><td>a b c d e f g h", 100_000),
    ("cells narrow", "<table style='width:1px'>", "<tr><td>a b c d e f g h", 100_000),
    ("boxes", "<p>", "<b>a</b> ", 400_000),
    ("boxes narrow", "<p style='width:9px'>", "<b>a b c d</b> ", 200_000),
    ("boxes painted", "<p style='width:9px'>", "<mark>a b c d</mark> ", 200_000),
    ("box painted", "<p style='width:9px'><mark>", "a ", 1_000_000),
    ("boxes in boxes", "<p style='width:9px'><b><i><u><span><em>", "a ", 1_000_000),
    ("colors", "<p>", "<font color=red>a</font> b ", 200_000),
    ("links", "<p style='width:9px'>", "<a href=x>a b c d</a> ", 200_000),
    ("paragraphs", "", "<p>a b c d", 200_000),
    ("made", "<style>p::before{content:attr(t)}</style><p style='width:9px' t='", "a ", 1_000_000),
    ("made each", "<style>b::before{content:'a b c d '}</style><p style='width:9px'>", "<b></b>", 200_000),
    ("in blocks", "<div style='width:9px'>", "<div>a b c d e f g h i j k l m n o p q r s t", 50_000),
];

/// Half a million words as long as those of a story, in paragraphs, with a
/// space after each.
fn novel() -> String {
    let words = "the of and it was that had when upon there would little nothing \
                 morning remember in a to he she";
    let words: Vec<&str> = words.split_whitespace().collect();
    let (mut out, mut n) = (String::new(), 1u32);
    for i in 0..550_000 {
        if i % 90 == 0 {
            out.push_str("<p>");
        }
        n = n.wrapping_mul(1_103_515_245).wrapping_add(12345);
        out.push_str(words[(n >> 16) as usize % words.len()]);
        // Not all of them are the same few.
        if n % 7 == 0 {
            out.push_str(&format!("{}", (n >> 20) as u8 as char).replace(['<', '&'], "e"));
        }
        out.push(' ');
    }
    out
}

pub fn all(s: &Settings) {
    let id = std::process::id();
    let page = std::env::temp_dir().join(format!("page-check-texts-{id}.html"));
    let screen = page.with_extension("png");
    let mut bad = 0;
    for (name, open, text, count) in PAGES {
        if !s.paths.is_empty() && !s.paths.iter().any(|w| name.contains(&**w)) {
            continue;
        }
        let text = match *name {
            "novel" => novel(),
            _ => text.repeat(*count),
        };
        std::fs::write(&page, format!("<!doctype html>{open}{text}'>"))
            .expect("there is room for one page");
        let mut child = Command::new(std::env::current_exe().expect("this program"));
        child.arg("paint").args([&page, &screen]);
        child.args(["0", "2000", "--heap", "64"]);
        child.env("MallocLargeCache", "0").env("PATIENCE", "30");
        let (said, took, most) = crate::deep::result(child, s.limit.max(LONG));
        let is_bad = said != "fine" || most > MOST;
        bad += usize::from(is_bad);
        let mark = if is_bad { "BAD" } else { "ok" };
        println!(
            "{mark} {most} MB, {:.1} s, {said}: {name}",
            took.as_secs_f64()
        );
    }
    let _ = std::fs::remove_file(&page);
    let _ = std::fs::remove_file(&screen);
    println!("{bad} take too much");
    std::process::exit(i32::from(bad > 0));
}
const LONG: std::time::Duration = std::time::Duration::from_secs(120);
