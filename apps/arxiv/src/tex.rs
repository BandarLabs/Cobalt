//! The TeX that arXiv metadata carries, turned into the text it stands for.
//!
//! Authors type their titles, abstracts and names the way they would in a
//! paper, and arXiv passes them through as typed. A name arrives as
//! "Gr{\'e}goire" or "Gr{é}gory", a title as "Fig.~3 and the \emph{only} case",
//! and on the panel the braces and backslashes read as a broken application.
//!
//! Mathematics between `$` signs or `\(` and `\)` is written out as a line of
//! text, "$10^{-3}$" as "10⁻³", because these places hold only text. A formula
//! with any part that cannot be written that way is left exactly as typed: the
//! source is still readable where a half-decoded formula is not.

use unicode_normalization::UnicodeNormalization as _;

/// Accents written as a symbol after the backslash, as in `\'e`.
fn symbol_accent(symbol: char) -> Option<char> {
    Some(match symbol {
        '\'' => '\u{301}',
        '`' => '\u{300}',
        '^' => '\u{302}',
        '"' => '\u{308}',
        '~' => '\u{303}',
        '=' => '\u{304}',
        '.' => '\u{307}',
        _ => return None,
    })
}

/// Accents written as a one-letter command, as in `\v{s}` or `\c c`.
fn letter_accent(name: &str) -> Option<char> {
    Some(match name {
        "u" => '\u{306}',
        "v" => '\u{30c}',
        "H" => '\u{30b}',
        "c" => '\u{327}',
        "k" => '\u{328}',
        "r" => '\u{30a}',
        "d" => '\u{323}',
        "b" => '\u{331}',
        _ => return None,
    })
}

/// Commands that stand for a character of their own.
fn named(name: &str) -> Option<&'static str> {
    Some(match name {
        "ss" => "ß",
        "o" => "ø",
        "O" => "Ø",
        "aa" => "å",
        "AA" => "Å",
        "ae" => "æ",
        "AE" => "Æ",
        "oe" => "œ",
        "OE" => "Œ",
        "l" => "ł",
        "L" => "Ł",
        "i" => "ı",
        "j" => "ȷ",
        "dh" => "ð",
        "DH" => "Ð",
        "th" => "þ",
        "TH" => "Þ",
        "ng" => "ŋ",
        "NG" => "Ŋ",
        "dj" => "đ",
        "DJ" => "Đ",
        "textendash" => "\u{2013}",
        "textemdash" => "\u{2014}",
        "ldots" | "dots" | "textellipsis" => "\u{2026}",
        "textquoteleft" => "\u{2018}",
        "textquoteright" => "\u{2019}",
        "textquotedblleft" => "\u{201c}",
        "textquotedblright" => "\u{201d}",
        "S" => "§",
        "P" => "¶",
        "copyright" => "©",
        "pounds" => "£",
        "euro" => "€",
        "LaTeX" => "LaTeX",
        "TeX" => "TeX",
        _ => return None,
    })
}

/// Commands that only style what follows them, whose text is kept and whose
/// name is dropped: `\emph{only}` is "only", and so is `{\it only}`.
fn styling(name: &str) -> bool {
    matches!(
        name,
        "emph"
            | "textit"
            | "textbf"
            | "texttt"
            | "textrm"
            | "textsc"
            | "textsf"
            | "textsl"
            | "textup"
            | "textnormal"
            | "underline"
            | "mbox"
            | "it"
            | "bf"
            | "em"
            | "sc"
            | "tt"
            | "rm"
            | "sl"
            | "sf"
            | "itshape"
            | "bfseries"
            | "scshape"
            | "ttfamily"
            | "upshape"
            | "normalfont"
    )
}

/// The text a TeX-typed title, abstract or name stands for.
#[must_use]
pub fn untex(text: &str) -> String {
    // Most metadata has no TeX in it at all, and is handed back untouched.
    if !text.contains(['\\', '{', '}', '~', '`', '$']) && !text.contains("''") {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        match c {
            '$' => {
                // Read to the matching sign, `$$` included.
                let fence = if chars.get(at + 1) == Some(&'$') {
                    2
                } else {
                    1
                };
                if let Some(end) = closing_dollar(&chars, at + fence, fence) {
                    let inside: String = chars[at + fence..end].iter().collect();
                    // Two prices in a sentence have a pair of signs between
                    // them as well, and a space inside only one of the two.
                    if inside.starts_with(char::is_whitespace)
                        != inside.ends_with(char::is_whitespace)
                    {
                        out.push('$');
                        at += 1;
                        continue;
                    }
                    match kobo_html::math::written(&inside) {
                        Some(written) => out.push_str(&written),
                        None => out.extend(&chars[at..end + fence]),
                    }
                    at = end + fence;
                } else {
                    out.push('$');
                    at += 1;
                }
            }
            '\\' => at = command(&chars, at, &mut out),
            '{' | '}' => at += 1,
            // A tie joins two words, as in "Fig.~3". After a space or a
            // bracket it is the plain-text "about", as in "~90%", and stays.
            '~' if at > 0 && !matches!(chars[at - 1], ' ' | '(' | '[') => {
                out.push(' ');
                at += 1;
            }
            '`' if chars.get(at + 1) == Some(&'`') => {
                out.push('\u{201c}');
                at += 2;
            }
            '\'' if chars.get(at + 1) == Some(&'\'') => {
                out.push('\u{201d}');
                at += 2;
            }
            _ => {
                out.push(c);
                at += 1;
            }
        }
    }
    // An accent is written as the letter and then a combining mark, and
    // composed here into the one character a font has a glyph for.
    out.nfc().collect()
}

/// Where the `$` (or `$$`) that closes a formula opened before `from` is.
fn closing_dollar(chars: &[char], from: usize, fence: usize) -> Option<usize> {
    let mut at = from;
    while at < chars.len() {
        match chars[at] {
            '\\' => at += 2,
            '$' if fence == 1 || chars.get(at + 1) == Some(&'$') => return Some(at),
            _ => at += 1,
        }
    }
    None
}

/// Decodes the command starting at the backslash at `at`, and returns where
/// reading carries on.
fn command(chars: &[char], at: usize, out: &mut String) -> usize {
    let Some(&next) = chars.get(at + 1) else {
        out.push('\\');
        return at + 1;
    };
    // A formula written `\( ... \)` or `\[ ... \]` is read like `$`.
    if next == '(' || next == '[' {
        let close = if next == '(' { ')' } else { ']' };
        let mut end = at + 2;
        while end + 1 < chars.len() && !(chars[end] == '\\' && chars[end + 1] == close) {
            end += 1;
        }
        let stop = (end + 2).min(chars.len());
        let inside: String = chars[at + 2..end.max(at + 2)].iter().collect();
        match kobo_html::math::written(&inside) {
            Some(written) if stop == end + 2 => out.push_str(&written),
            _ => out.extend(&chars[at..stop]),
        }
        return stop;
    }
    if let Some(mark) = symbol_accent(next) {
        return accented(chars, at + 2, mark, out);
    }
    if !next.is_ascii_alphabetic() {
        // An escaped character, or a spacing command.
        match next {
            '&' | '%' | '$' | '#' | '_' | '{' | '}' => out.push(next),
            ' ' | ',' | ';' | ':' | '!' | '\\' => out.push(' '),
            '-' => {}
            _ => {
                out.push('\\');
                out.push(next);
            }
        }
        return at + 2;
    }
    let end = (at + 1..chars.len())
        .find(|&index| !chars[index].is_ascii_alphabetic())
        .unwrap_or(chars.len());
    let name: String = chars[at + 1..end].iter().collect();
    // An environment, which in an abstract is a displayed equation, is
    // copied through to its \end like any other formula.
    if name == "begin" {
        return environment(chars, at, end, out);
    }
    // A link reads as its text; the address is not for reading on a panel.
    if name == "href" {
        let text_from = group_end(chars, end);
        let text_to = group_end(chars, text_from);
        if text_to > text_from + 1 {
            out.extend(&chars[text_from + 1..text_to - 1]);
        }
        return text_to;
    }
    if name == "url" {
        return swallow_space(chars, end);
    }
    if let Some(mark) = letter_accent(&name) {
        return accented(chars, end, mark, out);
    }
    if let Some(text) = named(&name) {
        out.push_str(text);
        return swallow_space(chars, end);
    }
    if styling(&name) {
        return swallow_space(chars, end);
    }
    // A command this does not know is left as typed rather than guessed at,
    // with its argument, whose braces are part of what was typed.
    out.push('\\');
    out.push_str(&name);
    let mut stop = end;
    if chars.get(stop) == Some(&'[') {
        stop = (stop..chars.len())
            .find(|&index| chars[index] == ']')
            .map_or(chars.len(), |close| close + 1);
    }
    let stop = group_end(chars, stop);
    out.extend(&chars[end..stop]);
    stop
}

/// Just past the brace group that opens at `at`, or `at` if none opens there.
fn group_end(chars: &[char], at: usize) -> usize {
    if chars.get(at) != Some(&'{') {
        return at;
    }
    let mut depth = 0usize;
    let mut stop = at;
    while stop < chars.len() {
        match chars[stop] {
            '\\' => stop += 1,
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return stop + 1;
                }
            }
            _ => {}
        }
        stop += 1;
    }
    chars.len()
}

/// Copies `\begin{name} ... \end{name}` through as typed, starting at the
/// backslash at `at` with the command's name ending at `end`.
fn environment(chars: &[char], at: usize, end: usize, out: &mut String) -> usize {
    let group = group_end(chars, end);
    if group <= end + 2 {
        out.push_str("\\begin");
        return end;
    }
    let name: String = chars[end + 1..group - 1].iter().collect();
    let marker: Vec<char> = format!("\\end{{{name}}}").chars().collect();
    let stop = (group..chars.len())
        .find(|&index| chars[index..].starts_with(&marker))
        .map_or(chars.len(), |found| found + marker.len());
    out.extend(&chars[at..stop]);
    stop
}

/// Writes the letter an accent applies to, then the accent's combining mark.
///
/// The letter comes as `{e}`, `e`, ` e` or `\i`, and a dotless i under an
/// accent is the ordinary i the font composes the accent onto.
fn accented(chars: &[char], from: usize, mark: char, out: &mut String) -> usize {
    let mut at = from;
    while chars.get(at) == Some(&' ') {
        at += 1;
    }
    let braced = chars.get(at) == Some(&'{');
    if braced {
        at += 1;
    }
    let letter = match chars.get(at) {
        Some('\\') if matches!(chars.get(at + 1), Some('i' | 'j')) => {
            let plain = if chars[at + 1] == 'i' { 'i' } else { 'j' };
            // A command name ends at a space, which TeX then eats.
            at = swallow_space(chars, at + 2);
            Some(plain)
        }
        Some(&c) if c != '}' => {
            at += 1;
            Some(c)
        }
        _ => None,
    };
    if braced {
        while chars.get(at) == Some(&' ') {
            at += 1;
        }
        if chars.get(at) == Some(&'}') {
            at += 1;
        }
    }
    if let Some(letter) = letter {
        out.push(letter);
        out.push(mark);
    }
    at
}

/// TeX ends a command's name at the first non-letter and eats one space after
/// it, or an empty group: "Stra\ss e" is "Straße", "\o{}ster" is "øster".
fn swallow_space(chars: &[char], at: usize) -> usize {
    if chars.get(at) == Some(&' ') {
        at + 1
    } else if chars.get(at) == Some(&'{') && chars.get(at + 1) == Some(&'}') {
        at + 2
    } else {
        at
    }
}

#[cfg(test)]
mod tests {
    use super::untex;

    #[test]
    fn braces_around_a_name_are_not_part_of_it() {
        assert_eq!(untex("Gr{é}gory Smits"), "Grégory Smits");
        assert_eq!(untex("{Hern{\\'a}ndez}"), "Hernández");
    }

    #[test]
    fn accents_typed_for_tex_become_the_letters_they_stand_for() {
        assert_eq!(untex("Gr\\'egoire"), "Grégoire");
        assert_eq!(untex("M\\\"uller and M{\\\"u}ller"), "Müller and Müller");
        assert_eq!(untex("Ho\\v{s}ek and \\v Ceh"), "Hošek and Čeh");
        assert_eq!(
            untex("Fran\\c{c}ois and Fran\\c cois"),
            "François and François"
        );
        assert_eq!(untex("Erd\\H{o}s"), "Erdős");
        assert_eq!(untex("Garc\\'{\\i}a and Garc\\'\\i a"), "García and García");
        assert_eq!(untex("Jo\\~ao and \\^Ile"), "João and Île");
        assert_eq!(untex("\\k{a}"), "ą");
    }

    #[test]
    fn letters_tex_names_become_those_letters() {
        assert_eq!(untex("Stra\\ss e"), "Straße");
        assert_eq!(untex("S\\o{}ren and \\O ystein"), "Søren and Øystein");
        assert_eq!(
            untex("\\L{}ukasz and \\AA ngstr\\\"om"),
            "Łukasz and Ångström"
        );
    }

    #[test]
    fn styling_is_dropped_and_its_text_kept() {
        assert_eq!(untex("the \\emph{only} case"), "the only case");
        assert_eq!(untex("a {\\it fast} method"), "a fast method");
        assert_eq!(untex("\\textbf{Bold} claim"), "Bold claim");
    }

    #[test]
    fn escapes_spacing_and_quotes_read_as_text() {
        assert_eq!(untex("R\\&D at 50\\% and a\\_b"), "R&D at 50% and a_b");
        assert_eq!(untex("Fig.~3 by H.~A.~Levine"), "Fig. 3 by H. A. Levine");
        // After a space or a bracket a tilde means "about", and stays.
        assert_eq!(
            untex("on ~188,000 papers (~this) {x}"),
            "on ~188,000 papers (~this) x"
        );
        assert_eq!(untex("``quoted''"), "\u{201c}quoted\u{201d}");
        assert_eq!(untex("and so on\\ldots"), "and so on\u{2026}");
        assert_eq!(
            untex("see \\href{https://arxiv.org/abs/2202.06897}{2202.06897}."),
            "see 2202.06897."
        );
        assert_eq!(untex("at \\url{https://x.org/a}"), "at https://x.org/a");
    }

    #[test]
    fn mathematics_is_written_out_as_a_line_of_text() {
        assert_eq!(
            untex("a bound of $O(n^{2})$ for {graphs} and $$\\sum_{i} x_i$$"),
            "a bound of O(n²) for graphs and ∑ᵢxᵢ"
        );
        assert_eq!(untex("cost \\(n^{2}\\) in {time}"), "cost n² in time");
        assert_eq!(untex("a $^{18}$F and CO$_2$ study"), "a ¹⁸F and CO₂ study");
        assert_eq!(
            untex("the equation \\[ u^{\\frac{n+2}{n-2}} \\setminus\\{0\\} \\] in {R}"),
            "the equation u^((n+2)/(n\u{2212}2)) \\ {0} in R"
        );
    }

    #[test]
    fn mathematics_with_an_unknown_part_is_left_exactly_as_typed() {
        assert_eq!(
            untex("at $10\\,\\jpsi^{2}$ and {then} \\(\\jpsi\\)"),
            "at $10\\,\\jpsi^{2}$ and then \\(\\jpsi\\)"
        );
        let equation = "with \\begin{equation*} |u|^{p-2}u \\\\ v \\end{equation*} for {all}";
        assert_eq!(
            untex(equation),
            "with \\begin{equation*} |u|^{p-2}u \\\\ v \\end{equation*} for all"
        );
    }

    #[test]
    fn a_price_is_not_the_start_of_a_formula() {
        assert_eq!(untex("costs \\$5 and $x$"), "costs $5 and x");
        assert_eq!(untex("US$ {5}"), "US$ 5");
        assert_eq!(
            untex("from $5 and $10 to $n^2$ dollars"),
            "from $5 and $10 to n² dollars"
        );
    }

    #[test]
    fn plain_text_and_unknown_commands_are_left_alone() {
        assert_eq!(
            untex("Attention is all you need"),
            "Attention is all you need"
        );
        assert_eq!(untex("see \\cite{x} and {y}"), "see \\cite{x} and y");
        assert_eq!(
            untex("as in \\cite[Section~1]{CMS}."),
            "as in \\cite[Section~1]{CMS}."
        );
        assert_eq!(untex("it's a 'quote'"), "it's a 'quote'");
    }
}
