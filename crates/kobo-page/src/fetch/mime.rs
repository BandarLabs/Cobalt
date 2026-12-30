//! MIME types: reading them, writing them, and what a list of
//! `Content-Type` headers comes to.

/// Text here stands for bytes, one character for each.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Mime {
    pub kind: String,
    pub sub: String,
    pub params: Vec<(String, String)>,
}

pub fn is_token(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}
fn is_space(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | ' ')
}

impl Mime {
    pub fn parse(s: &str) -> Option<Mime> {
        let s = s.trim_matches(is_space);
        let (kind, rest) = s.split_once('/')?;
        let (sub, mut rest) = rest.split_at(rest.find(';').unwrap_or(rest.len()));
        let sub = sub.trim_end_matches(is_space);
        if !is_token(kind) || !is_token(sub) {
            return None;
        }
        let mut params: Vec<(String, String)> = Vec::new();
        while let Some(s) = rest.strip_prefix(';') {
            let s = s.trim_start_matches(is_space);
            let (name, after) = s.split_at(s.find([';', '=']).unwrap_or(s.len()));
            let Some(after) = after.strip_prefix('=') else {
                rest = after;
                continue;
            };
            let value;
            if after.starts_with('"') {
                let (v, more) = quoted(after);
                value = v;
                rest = &more[more.find(';').unwrap_or(more.len())..];
            } else {
                let (v, more) = after.split_at(after.find(';').unwrap_or(after.len()));
                value = v.trim_end_matches(is_space).to_string();
                rest = more;
                if value.is_empty() {
                    continue;
                }
            }
            let name = name.to_ascii_lowercase();
            let fine = value
                .chars()
                .all(|c| matches!(c, '\t' | ' '..='~' | '\u{80}'..='\u{ff}'));
            if is_token(&name) && fine && !params.iter().any(|p| p.0 == name) {
                params.push((name, value));
            }
        }
        Some(Mime {
            kind: kind.to_ascii_lowercase(),
            sub: sub.to_ascii_lowercase(),
            params,
        })
    }
    pub fn essence(&self) -> String {
        format!("{}/{}", self.kind, self.sub)
    }
    /// What another page may learn of it: the kind of thing it is, without what
    /// a server says of its own. Empty for what no page can show.
    pub fn minimal(&self) -> String {
        let own = self.essence();
        if crate::script::is_js_mime(&own) {
            return "text/javascript".into();
        }
        if self.sub == "json" && matches!(&*self.kind, "application" | "text")
            || self.sub.ends_with("+json")
        {
            return "application/json".into();
        }
        if own == "image/svg+xml" {
            return own;
        }
        if self.is_xml() {
            return "application/xml".into();
        }
        const SHOWN: [&str; 23] = [
            "text/html",
            "text/css",
            "text/plain",
            "text/vtt",
            "image/png",
            "image/jpeg",
            // Not a registered name, but a common one.
            "image/jpg",
            "image/gif",
            "image/webp",
            "image/avif",
            "image/bmp",
            "image/x-icon",
            "image/vnd.microsoft.icon",
            "font/woff",
            "font/woff2",
            "font/ttf",
            "font/otf",
            "audio/mpeg",
            "audio/ogg",
            "audio/wav",
            "video/mp4",
            "video/webm",
            "application/wasm",
        ];
        match SHOWN.contains(&&*own) {
            true => own,
            false => String::new(),
        }
    }
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|p| p.0 == name)
            .map(|p| p.1.as_str())
    }
    pub fn set_param(&mut self, name: &str, value: &str) {
        match self.params.iter_mut().find(|p| p.0 == name) {
            Some(p) => p.1 = value.into(),
            None => self.params.push((name.into(), value.into())),
        }
    }
    pub fn write(&self) -> String {
        let mut s = self.essence();
        for (name, value) in &self.params {
            s.push(';');
            s.push_str(name);
            s.push('=');
            if is_token(value) {
                s.push_str(value);
                continue;
            }
            s.push('"');
            for c in value.chars() {
                if matches!(c, '"' | '\\') {
                    s.push('\\');
                }
                s.push(c);
            }
            s.push('"');
        }
        s
    }
    pub fn is_xml(&self) -> bool {
        self.sub.ends_with("+xml") || matches!(&*self.essence(), "text/xml" | "application/xml")
    }
    pub fn is_html(&self) -> bool {
        self.essence() == "text/html"
    }
}
/// A string in quotes at the start of `s`, without them, and what follows.
fn quoted(s: &str) -> (String, &str) {
    let mut out = String::new();
    let mut chars = s[1..].char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return (out, &s[i + 2..]),
            '\\' => out.push(chars.next().map_or('\\', |x| x.1)),
            c => out.push(c),
        }
    }
    (out, "")
}
/// Splits a header's value at commas, but not at those in quotes.
pub fn split_header(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut now = String::new();
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        match c {
            '"' => {
                let (_, more) = quoted(rest);
                now.push_str(&rest[..rest.len() - more.len()]);
                rest = more;
                continue;
            }
            ',' => out.push(std::mem::take(&mut now)),
            c => now.push(c),
        }
        rest = &rest[c.len_utf8()..];
    }
    out.push(now);
    for s in &mut out {
        *s = s.trim_matches(|c| matches!(c, ' ' | '\t')).to_string();
    }
    out
}
/// The type that `Content-Type` headers name, joined by commas. The last one
/// that can be read counts, with the charset of one before it of the same kind.
pub fn of_header(value: Option<&str>) -> Option<Mime> {
    let mut found: Option<Mime> = None;
    let mut charset: Option<String> = None;
    for part in split_header(value?) {
        let Some(mut m) = Mime::parse(&part) else {
            continue;
        };
        if m.essence() == "*/*" {
            continue;
        }
        let own = m.param("charset").map(str::to_string);
        let is_new = found.as_ref().is_none_or(|f| f.essence() != m.essence());
        if is_new || own.is_some() {
            charset = own;
        } else if let Some(c) = &charset {
            m.set_param("charset", c);
        }
        found = Some(m);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_type_counts_and_keeps_the_charset_of_its_like() {
        let t = |s| of_header(Some(s)).map(|m| m.write());
        assert_eq!(
            t("text/plain;charset=gbk, text/plain").as_deref(),
            Some("text/plain;charset=gbk")
        );
        assert_eq!(
            t("text/plain;charset=gbk, text/html").as_deref(),
            Some("text/html")
        );
        assert_eq!(t("text/html, */*").as_deref(), Some("text/html"));
    }
}
