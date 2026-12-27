//! A formula's TeX, written out as a line of text.
//!
//! The rest of this module reads `MathML`, which has already decided what the
//! source means. An abstract or a title has no `MathML`: it arrives as its
//! author typed it, `$\mathcal{O}(10^{-3})$` and all, and it is shown in
//! places that hold only text. A line saying `O(10⁻³)` is what those places
//! can carry.
//!
//! This is not a TeX engine. It knows the commands people put in abstracts,
//! and anything else is refused whole, so that a caller can leave the formula
//! as it was typed. Source an expert can read is better than a formula with a
//! piece missing from it.

use super::scripts::raised;
use super::{grouped, push_characters};

/// How deeply groups may nest before a formula is refused.
const DEEPEST: usize = 24;

/// Writes a formula out as text, or refuses it when any part is unfamiliar.
///
/// `tex` is the source without the dollar signs round it.
#[must_use]
pub fn text(tex: &str) -> Option<String> {
    let mut reader = Reader {
        chars: tex.chars().collect(),
        at: 0,
        depth: 0,
    };
    let mut line = Line::default();
    reader.run(&mut line, false)?;
    let text = line.out.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then_some(text)
}

/// The line being written, and what the next thing on it has to know.
#[derive(Default)]
struct Line {
    out: String,
    /// The last thing written was the name of a function, which stands apart
    /// from its argument: `log n` and not `logn`.
    named: bool,
}

impl Line {
    /// Whether something stands to the left for an operator to act on.
    ///
    /// The same sign is two things. In `a - b` it joins, and is spaced; in
    /// `10^{-3}` or `(-1)` it belongs to what follows it.
    fn has_left(&self) -> bool {
        self.out.trim_end().chars().next_back().is_some_and(|last| {
            !matches!(
                last,
                '(' | '[' | '{' | '⟨' | '⌈' | '⌊' | ',' | ';' | ':' | '/' | '='
            )
        })
    }

    fn word(&mut self, text: &str) {
        if self.named && text.starts_with(|c: char| c.is_alphanumeric() || c == '√') {
            self.out.push(' ');
        }
        self.named = false;
        push_characters(text, &mut self.out);
    }

    /// A character the page can draw as it is.
    fn symbol(&mut self, symbol: &str) {
        if self.named && symbol.starts_with(char::is_alphabetic) {
            self.out.push(' ');
        }
        self.named = false;
        self.out.push_str(symbol);
    }

    /// The name of a function, set apart from a letter or digit either side.
    fn name(&mut self, name: &str) {
        if self
            .out
            .ends_with(|c: char| c.is_alphanumeric() || c == ')')
        {
            self.out.push(' ');
        }
        self.out.push_str(name);
        self.named = true;
    }

    /// A sign between two things, with a space on both sides of it.
    fn between(&mut self, sign: &str) {
        self.named = false;
        if self.has_left() {
            self.out.push(' ');
            push_characters(sign, &mut self.out);
            self.out.push(' ');
        } else {
            push_characters(sign, &mut self.out);
        }
    }
}

struct Reader {
    chars: Vec<char>,
    at: usize,
    depth: usize,
}

impl Reader {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn skip_space(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.at += 1;
        }
    }

    /// Reads to the end, or to the brace that closes the group being read.
    fn run(&mut self, line: &mut Line, grouped: bool) -> Option<()> {
        self.depth += 1;
        if self.depth > DEEPEST {
            return None;
        }
        loop {
            let Some(c) = self.peek() else {
                self.depth -= 1;
                return (!grouped).then_some(());
            };
            if c == '}' {
                if !grouped {
                    return None;
                }
                self.at += 1;
                self.depth -= 1;
                return Some(());
            }
            self.one(line)?;
        }
    }

    /// Reads one thing: a character, a group, a script or a command.
    fn one(&mut self, line: &mut Line) -> Option<()> {
        let c = self.peek()?;
        self.at += 1;
        match c {
            '{' => self.run(line, true)?,
            '^' | '_' => {
                let small = self.argument()?;
                super::attach(&mut line.out, if c == '^' { "^" } else { "_" }, &small);
            }
            '\\' => self.command(line)?,
            '\'' => {
                line.named = false;
                line.out.push('\u{2032}');
            }
            '=' | '<' | '>' => line.between(c.encode_utf8(&mut [0; 4])),
            // Spaced where its author spaced it: `n-1` and `n - 1` are both
            // typed, and mean the same thing at two lengths.
            '+' | '-' => {
                let sign = if c == '-' { "\u{2212}" } else { "+" };
                let apart = self.at >= 2
                    && self.chars[self.at - 2].is_whitespace()
                    && self.peek().is_some_and(char::is_whitespace);
                if apart {
                    line.between(sign);
                } else {
                    line.word(sign);
                }
            }
            ':' | ';' => {
                line.named = false;
                line.out.push(c);
                if self.peek().is_some_and(char::is_whitespace) {
                    line.out.push(' ');
                }
            }
            '*' => line.word("\u{2217}"),
            ',' => {
                line.named = false;
                line.out.push(',');
                // `10,000` was typed as a number and `(2,3)` as a pair.
                let digits = self.chars[self.at..]
                    .iter()
                    .take_while(|c| c.is_ascii_digit())
                    .count();
                let number =
                    digits == 3 && line.out[..line.out.len() - 1].ends_with(char::is_numeric);
                if !number && self.peek().is_some_and(|next| next != '}') {
                    line.out.push(' ');
                }
            }
            '~' => line.out.push(' '),
            // An alignment, a parameter or a comment: not a formula in a
            // sentence.
            '&' | '#' | '%' | '$' | '}' => return None,
            c if c.is_whitespace() => {}
            // Greek and signs the metadata already carries as characters.
            '≤' | '≥' | '≠' | '≈' | '∼' | '≃' | '≅' | '≡' | '∈' | '⊂' | '⊆' | '→' | '×' | '±' =>
            {
                line.between(c.encode_utf8(&mut [0; 4]));
            }
            c => line.word(c.encode_utf8(&mut [0; 4])),
        }
        Some(())
    }

    /// Reads the argument of a command or of a script, written on its own.
    fn argument(&mut self) -> Option<String> {
        self.skip_space();
        let mut line = Line::default();
        match self.peek()? {
            // A script has nothing to be a script of, or an argument is owed.
            '}' | '^' | '_' => return None,
            '{' => {
                self.at += 1;
                self.run(&mut line, true)?;
            }
            _ => self.one(&mut line)?,
        }
        Some(line.out.trim().to_owned())
    }

    /// The characters of a group exactly as they stand, spaces included.
    fn words(&mut self) -> Option<String> {
        self.skip_space();
        if self.peek()? != '{' {
            return self.argument();
        }
        self.at += 1;
        let mut words = String::new();
        loop {
            let c = self.peek()?;
            self.at += 1;
            match c {
                '}' => return Some(words),
                // Mathematics inside the words inside the mathematics.
                '{' | '$' => return None,
                '\\' => match self.peek()? {
                    escaped @ ('%' | '&' | '#' | '_' | '$') => {
                        words.push(escaped);
                        self.at += 1;
                    }
                    ' ' | ',' => {
                        words.push(' ');
                        self.at += 1;
                    }
                    _ => return None,
                },
                '~' => words.push(' '),
                c => words.push(c),
            }
        }
    }

    fn command(&mut self, line: &mut Line) -> Option<()> {
        let first = self.peek()?;
        self.at += 1;
        if !first.is_ascii_alphabetic() {
            match first {
                '{' | '}' | '%' | '&' | '#' | '_' | '$' => {
                    line.word(first.encode_utf8(&mut [0; 4]));
                }
                '|' => line.word("\u{2016}"),
                ' ' | ',' | ';' | ':' | '>' => {
                    line.named = false;
                    line.out.push(' ');
                }
                '!' | '/' => {}
                _ => return None,
            }
            return Some(());
        }
        let mut name = String::from(first);
        while let Some(c) = self.peek().filter(char::is_ascii_alphabetic) {
            name.push(c);
            self.at += 1;
        }
        self.named(&name, line)
    }

    fn named(&mut self, name: &str, line: &mut Line) -> Option<()> {
        if let Some(sign) = relation(name) {
            line.between(sign);
            return Some(());
        }
        if let Some(symbol) = symbol(name) {
            line.symbol(symbol);
            return Some(());
        }
        if FUNCTIONS.contains(&name) {
            line.name(name);
            return Some(());
        }
        match name {
            "frac" | "tfrac" | "dfrac" | "nicefrac" | "sfrac" => {
                let over = self.argument()?;
                let under = self.argument()?;
                line.word(&format!("{}/{}", grouped(&over), grouped(&under)));
            }
            "sqrt" => {
                self.skip_space();
                if self.peek() == Some('[') {
                    let close = self.chars[self.at..].iter().position(|c| *c == ']')?;
                    let degree: String = self.chars[self.at + 1..self.at + close].iter().collect();
                    self.at += close + 1;
                    line.word(&raised(degree.trim())?);
                }
                let under = self.argument()?;
                line.word(&format!("√{}", grouped(&under)));
            }
            "mathbb" | "Bbb" | "mathds" => {
                for letter in self.argument()?.chars() {
                    line.named = false;
                    line.out.push(blackboard(letter));
                }
            }
            "text" | "textrm" | "textit" | "textbf" | "textsf" | "texttt" | "textsc" | "textup"
            | "textnormal" | "mbox" | "hbox" => {
                let words = self.words()?;
                line.named = false;
                push_characters(&words, &mut line.out);
            }
            "mathrm" | "mathbf" | "mathit" | "mathsf" | "mathtt" | "mathcal" | "mathscr"
            | "mathfrak" | "mathnormal" | "boldsymbol" | "bm" | "pmb" | "bold" | "mathbfcal"
            | "ensuremath" | "mathop" | "mathrel" | "mathbin" | "mathord" => {
                let letters = self.argument()?;
                line.word(&letters);
            }
            "operatorname" => {
                if self.peek() == Some('*') {
                    self.at += 1;
                }
                let name = self.argument()?;
                line.name(&name);
            }
            // The old way round: a style that lasts to the end of its group.
            "rm" | "bf" | "it" | "sf" | "tt" | "cal" | "sl" | "displaystyle" | "textstyle"
            | "scriptstyle" | "scriptscriptstyle" | "limits" | "nolimits" | "big" | "Big"
            | "bigg" | "Bigg" | "bigl" | "bigr" | "Bigl" | "Bigr" | "biggl" | "biggr" | "bigm" => {}
            "left" | "right" | "middle" => {
                self.skip_space();
                // The empty delimiter, there to balance its partner.
                if self.peek() == Some('.') {
                    self.at += 1;
                }
            }
            "not" => {
                self.skip_space();
                let mut struck = Line::default();
                self.one(&mut struck)?;
                line.between(match struck.out.trim() {
                    "=" => "≠",
                    "∈" => "∉",
                    "⊂" => "⊄",
                    "≡" => "≢",
                    _ => return None,
                });
            }
            "pmod" => {
                let modulus = self.argument()?;
                line.named = false;
                line.out.push_str(&format!(" (mod {modulus})"));
            }
            "bmod" | "mod" => line.between("mod"),
            "quad" | "qquad" => {
                line.named = false;
                line.out.push(' ');
            }
            _ => {
                let mark = accent(name)?;
                let under = self.argument()?;
                line.word(&accented(&under, mark));
            }
        }
        Some(())
    }
}

/// A double-struck letter where the page can draw one, the letter otherwise.
const fn blackboard(letter: char) -> char {
    match letter {
        'C' => 'ℂ',
        'H' => 'ℍ',
        'N' => 'ℕ',
        'P' => 'ℙ',
        'Q' => 'ℚ',
        'R' => 'ℝ',
        'Z' => 'ℤ',
        other => other,
    }
}

const FUNCTIONS: [&str; 34] = [
    "log", "ln", "lg", "exp", "sin", "cos", "tan", "cot", "sec", "csc", "sinh", "cosh", "tanh",
    "coth", "arcsin", "arccos", "arctan", "min", "max", "inf", "sup", "lim", "limsup", "liminf",
    "dim", "ker", "det", "gcd", "deg", "hom", "arg", "Pr", "argmin", "argmax",
];

/// Signs that stand between two things and are spaced on both sides.
fn relation(name: &str) -> Option<&'static str> {
    Some(match name {
        "le" | "leq" | "leqslant" | "leqq" => "≤",
        "ge" | "geq" | "geqslant" | "geqq" => "≥",
        "ne" | "neq" => "≠",
        "lt" => "<",
        "gt" => ">",
        "ll" => "≪",
        "gg" => "≫",
        "lesssim" => "≲",
        "gtrsim" => "≳",
        "approx" => "≈",
        "sim" => "∼",
        "simeq" => "≃",
        "cong" => "≅",
        "equiv" => "≡",
        "propto" => "∝",
        "in" => "∈",
        "ni" => "∋",
        "notin" => "∉",
        "subset" => "⊂",
        "subseteq" => "⊆",
        "subsetneq" => "⊊",
        "supset" => "⊃",
        "supseteq" => "⊇",
        "to" | "rightarrow" | "longrightarrow" => "→",
        "leftarrow" | "gets" => "←",
        "leftrightarrow" => "↔",
        "Rightarrow" | "implies" => "⇒",
        "Leftrightarrow" | "iff" => "⇔",
        "mapsto" => "↦",
        "hookrightarrow" => "↪",
        "times" => "×",
        "pm" => "±",
        "mp" => "∓",
        "cup" => "∪",
        "cap" => "∩",
        "setminus" => "∖",
        "oplus" => "⊕",
        "otimes" => "⊗",
        "wedge" | "land" => "∧",
        "vee" | "lor" => "∨",
        "circ" => "∘",
        "mid" => "|",
        "parallel" => "∥",
        "perp" => "⊥",
        "vdash" => "⊢",
        "colon" => ":",
        "div" => "÷",
        _ => return None,
    })
}

/// Characters that stand on their own.
fn symbol(name: &str) -> Option<&'static str> {
    Some(match name {
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" => "ϵ",
        "varepsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" => "θ",
        "vartheta" => "ϑ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "pi" => "π",
        "rho" => "ρ",
        "varrho" => "ϱ",
        "sigma" => "σ",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" => "ϕ",
        "varphi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Xi" => "Ξ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Upsilon" => "Υ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        "infty" => "∞",
        "ell" => "l",
        "hbar" => "ħ",
        "partial" => "∂",
        "nabla" => "∇",
        "forall" => "∀",
        "exists" => "∃",
        "emptyset" | "varnothing" => "∅",
        "neg" | "lnot" => "¬",
        "sum" => "∑",
        "prod" => "∏",
        "int" => "∫",
        "cdot" => "·",
        "bullet" => "•",
        "star" => "⋆",
        "ast" => "∗",
        "dagger" => "†",
        "ddagger" => "‡",
        "odot" => "⊙",
        "prime" => "′",
        "ldots" | "dots" | "dotsc" => "…",
        "cdots" | "dotsb" => "⋯",
        "langle" => "⟨",
        "rangle" => "⟩",
        "lceil" => "⌈",
        "rceil" => "⌉",
        "lfloor" => "⌊",
        "rfloor" => "⌋",
        "lbrace" => "{",
        "rbrace" => "}",
        "lvert" | "rvert" | "vert" => "|",
        "lVert" | "rVert" | "Vert" => "‖",
        "uparrow" => "↑",
        "downarrow" => "↓",
        "backslash" => "\\",
        "top" => "⊤",
        "Bbbk" => "k",
        // Not commands of TeX's own, but what half of all papers call the
        // number systems.
        "N" => "ℕ",
        "Z" => "ℤ",
        "Q" => "ℚ",
        "R" => "ℝ",
        "C" => "ℂ",
        "square" | "Box" => "□",
        "triangle" => "△",
        "angle" => "∠",
        "degree" => "°",
        _ => return None,
    })
}

/// The mark an accent leaves, as a combining character and standing alone.
fn accent(name: &str) -> Option<(char, char)> {
    Some(match name {
        "hat" | "widehat" => ('\u{302}', '^'),
        "bar" | "overline" => ('\u{304}', '\u{af}'),
        "tilde" | "widetilde" => ('\u{303}', '~'),
        "dot" => ('\u{307}', '\u{2d9}'),
        "ddot" => ('\u{308}', '\u{a8}'),
        "vec" => ('\u{20d7}', '\u{2192}'),
        "check" => ('\u{30c}', '\u{2c7}'),
        _ => return None,
    })
}

/// Sets an accent on a letter: `ẋ` where that is a character, and otherwise
/// the letter with the mark after it, as the rest of this module writes one.
fn accented(under: &str, (combining, alone): (char, char)) -> String {
    let mut letters = under.chars();
    if let (Some(letter), None) = (letters.next(), letters.next()) {
        if let Some(whole) = composed(letter, combining) {
            return whole.to_string();
        }
    }
    format!("{}{alone}", grouped(under))
}

/// The letters under an accent that are characters of their own, for the ones
/// papers use. A table rather than Unicode's own, which this crate has no
/// other use for.
const ACCENTED: [(char, &str, &str); 5] = [
    (
        '\u{302}',
        "acegijosuwyzACEGHIJOSUWYZ",
        "âĉêĝîĵôŝûŵŷẑÂĈÊĜĤÎĴÔŜÛŴŶẐ",
    ),
    ('\u{304}', "aegiouyAEGIOUY", "āēḡīōūȳĀĒḠĪŌŪȲ"),
    ('\u{303}', "aeinouvyAEINOUVY", "ãẽĩñõũṽỹÃẼĨÑÕŨṼỸ"),
    (
        '\u{307}',
        "abcdefghmnoprstwxyzABCDEFGHMNOPRSTWXYZ",
        "ȧḃċḋėḟġḣṁṅȯṗṙṡṫẇẋẏżȦḂĊḊĖḞĠḢṀṄȮṖṘṠṪẆẊẎŻ",
    ),
    ('\u{308}', "aehiotuwxyAEHIOUWXY", "äëḧïöẗüẅẍÿÄËḦÏÖÜẄẌŸ"),
];

fn composed(letter: char, mark: char) -> Option<char> {
    let (_, plain, whole) = ACCENTED.iter().find(|(at, _, _)| *at == mark)?;
    let at = plain.chars().position(|c| c == letter)?;
    whole.chars().nth(at)
}

#[cfg(test)]
mod tests {
    use super::text;

    fn written(tex: &str) -> String {
        text(tex).unwrap_or_else(|| panic!("{tex} was refused"))
    }

    #[test]
    fn a_power_and_an_index_are_raised_and_lowered() {
        assert_eq!(written("10^{-3}"), "10⁻³");
        assert_eq!(written("D_0"), "D₀");
        assert_eq!(written("x_i^2"), "xᵢ²");
        assert_eq!(written("^{18}"), "¹⁸");
        assert_eq!(written(r"M_\odot"), "M⊙");
        assert_eq!(written(r"C^\ast"), "C*");
        assert_eq!(written(r"A^\top B"), "AᵀB");
    }

    #[test]
    fn a_script_with_no_small_form_keeps_its_marker_whole() {
        assert_eq!(written("x^{q2}"), "x^(q2)");
        assert_eq!(written(r"2^{O(\sqrt{\log n})}"), "2^(O(√(log n)))");
        assert_eq!(written(r"E_\theta"), "E_θ");
    }

    #[test]
    fn a_letter_in_a_style_of_its_own_is_that_letter() {
        assert_eq!(written(r"\mathcal{O}(n)"), "O(n)");
        assert_eq!(written(r"{\mathsf B}"), "B");
        assert_eq!(written(r"\mathrm{SL}_2(\mathbb{Z})"), "SL₂(ℤ)");
        assert_eq!(written(r"\mathbb E"), "E");
        assert_eq!(written(r"\R^n"), "ℝⁿ");
        assert_eq!(written(r"j_{\rm max}"), "j_(max)");
        assert_eq!(written(r"E_\text{lab}"), "E_(lab)");
    }

    #[test]
    fn a_sign_is_spaced_when_it_joins_and_not_when_it_leads() {
        assert_eq!(written(r"\sim 8 \times 10^{-10}"), "∼8 × 10⁻¹⁰");
        assert_eq!(written(r"p\simeq2"), "p ≃ 2");
        assert_eq!(written("c=3/2"), "c = 3/2");
        assert_eq!(written(r"\pm 1"), "±1");
        assert_eq!(written("n-1"), "n\u{2212}1");
        assert_eq!(written("n - 1"), "n \u{2212} 1");
        assert_eq!(written(r"f: X \to Y"), "f: X → Y");
    }

    #[test]
    fn a_function_stands_apart_from_what_it_is_applied_to() {
        assert_eq!(written(r"n\log n"), "n log n");
        assert_eq!(written(r"\log_2 n"), "log₂ n");
        assert_eq!(written(r"\exp(x)"), "exp(x)");
        assert_eq!(written(r"\log\kappa"), "log κ");
        assert_eq!(written(r"\operatorname{rank} A"), "rank A");
    }

    #[test]
    fn a_fraction_says_where_each_half_ends() {
        assert_eq!(written(r"\frac{1}{2}"), "1/2");
        assert_eq!(written(r"\frac{a+b}{140}"), "(a+b)/140");
        assert_eq!(written(r"\sqrt[3]{x+1}"), "³√(x+1)");
    }

    #[test]
    fn a_comma_in_a_number_is_not_one_between_two_things() {
        assert_eq!(written("10,000"), "10,000");
        assert_eq!(written("10{,}000"), "10,000");
        assert_eq!(written("(2,3)"), "(2, 3)");
        assert_eq!(written(r"(\mathsf F,\mathsf C)"), "(F, C)");
    }

    #[test]
    fn an_accent_becomes_the_letter_that_has_it() {
        assert_eq!(written(r"\hat y"), "ŷ");
        assert_eq!(written(r"\bar{x}"), "x\u{af}");
        assert_eq!(written(r"\dot{\tilde{n}}"), "ñ\u{2d9}");
    }

    #[test]
    fn a_formula_with_an_unknown_part_is_refused_whole() {
        assert_eq!(text(r"10\,\jpsi"), None);
        assert_eq!(text(r"\begin{array}{c} a \end{array}"), None);
        assert_eq!(text("a & b"), None);
        assert_eq!(text("{x"), None);
        assert_eq!(text("x}"), None);
        assert_eq!(text("x^"), None);
        assert_eq!(text(""), None);
        assert_eq!(text(&"{".repeat(5_000)), None);
    }

    #[test]
    fn the_accented_letters_line_up_with_the_plain_ones() {
        for (_, plain, whole) in super::ACCENTED {
            assert_eq!(plain.chars().count(), whole.chars().count(), "{plain}");
        }
    }
}
