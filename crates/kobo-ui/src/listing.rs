//! Lightweight lexical accents for monochrome code panels. Tokenization
//! affects ink alone. The command wrapper still owns every line break.
use super::{
    draw_rich_text, measure_text_in, tone, Face, FontSize, Rect, Surface, TextPresentation,
};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[repr(u8)]
pub enum CodeSyntax {
    CStyle = 0,
    Script = 1,
    Sql = 2,
    Markup = 3,
}

impl CodeSyntax {
    #[must_use]
    pub fn for_language(name: &str) -> Option<Self> {
        Some(match name {
            "rust" | "rs" | "c" | "cpp" | "c++" | "js" | "jsx" | "javascript" | "ts"
            | "typescript" | "tsx" | "go" | "java" | "json" | "swift" | "csharp" | "cs"
            | "kotlin" => Self::CStyle,
            "python" | "py" | "ruby" | "rb" | "bash" | "sh" | "shell" | "zsh" | "yaml" | "yml"
            | "toml" => Self::Script,
            "sql" => Self::Sql,
            "xml" | "html" | "svg" | "xhtml" => Self::Markup,
            _ => return None,
        })
    }

    fn token(self, text: &str) -> (usize, Ink) {
        let comment = match self {
            Self::Script => "#",
            Self::CStyle => "//",
            Self::Sql => "--",
            Self::Markup => "<!--",
        };
        if text.starts_with(comment) {
            return (text.len(), Ink::Comment);
        }
        let first = text.as_bytes()[0];
        if matches!(first, b'"' | b'\'' | b'`') {
            let mut escape = false;
            for (at, &byte) in text.as_bytes().iter().enumerate().skip(1) {
                if !escape && byte == first {
                    return (at + 1, Ink::Literal);
                }
                escape = !escape && byte == b'\\';
            }
            return (text.len(), Ink::Literal);
        }
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let end = text.find(|c| !word(c)).unwrap_or(text.len());
        if end == 0 {
            return (text.chars().next().map_or(0, char::len_utf8), Ink::Plain);
        }
        let value = &text[..end];
        let ink = if first.is_ascii_digit()
            || matches!(
                value,
                "True" | "False" | "None" | "true" | "false" | "null" | "nil"
            ) {
            Ink::Literal
        } else if self == Self::Markup
            || matches!(
                value,
                "fn" | "def"
                    | "var"
                    | "let"
                    | "mut"
                    | "if"
                    | "else"
                    | "elif"
                    | "class"
                    | "struct"
                    | "impl"
                    | "pub"
                    | "use"
                    | "import"
                    | "from"
                    | "return"
                    | "for"
                    | "in"
                    | "while"
                    | "break"
                    | "continue"
                    | "match"
                    | "as"
                    | "async"
                    | "await"
                    | "const"
                    | "function"
                    | "export"
                    | "try"
                    | "except"
                    | "with"
                    | "do"
                    | "done"
                    | "then"
                    | "fi"
            )
            || (self == Self::Sql
                && matches!(
                    value.to_ascii_lowercase().as_str(),
                    "select"
                        | "from"
                        | "where"
                        | "join"
                        | "on"
                        | "group"
                        | "order"
                        | "by"
                        | "insert"
                        | "into"
                        | "values"
                        | "update"
                        | "set"
                        | "limit"
                        | "and"
                        | "or"
                        | "as"
                ))
        {
            Ink::Keyword
        } else {
            Ink::Plain
        };
        (end, ink)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Ink {
    Plain,
    Keyword,
    Literal,
    Comment,
}

pub(super) fn draw(
    surface: &mut Surface,
    lines: &[String],
    left: i32,
    mut y: i32,
    syntax: CodeSyntax,
    clip: Rect,
) {
    let size = FontSize::Body;
    let height = size.line_height_in(Face::Mono);
    for line in lines {
        let mut x = left;
        let mut rest = line.as_str();
        while !rest.is_empty() {
            let (len, ink) = syntax.token(rest);
            let (token, next) = rest.split_at(len);
            let width = measure_text_in(token, size, Face::Mono).0;
            let style = TextPresentation {
                strong: ink == Ink::Keyword,
                emphasis: ink == Ink::Literal,
                ..Default::default()
            };
            let tone = if ink == Ink::Comment {
                tone::MUTED
            } else {
                tone::INK
            };
            draw_rich_text(
                surface,
                token,
                Rect {
                    x,
                    y,
                    width,
                    height,
                },
                size,
                Face::Mono,
                style,
                tone,
                clip,
            );
            rest = next;
            x += width;
        }
        y += height;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quoted_comment_markers_and_non_ascii_text() {
        let syntax = CodeSyntax::Script;
        assert_eq!(syntax.token("def foo"), (3, Ink::Keyword));
        assert_eq!(syntax.token("'#é' # note"), (5, Ink::Literal));
        assert_eq!(syntax.token("# note"), (6, Ink::Comment));
        assert_eq!(CodeSyntax::Sql.token("SELECT x"), (6, Ink::Keyword));
        assert_eq!(CodeSyntax::for_language("plaintext"), None);
    }
}
