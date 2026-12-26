//! `data:` addresses.

use super::mime::Mime;
use crate::url::{percent_decode, Url};

/// The type and the bytes of a `data:` address.
pub fn read(url: &Url) -> Option<(Mime, Vec<u8>)> {
    let text = url.without_fragment();
    let (kind, body) = text.strip_prefix("data:")?.split_once(',')?;
    let body = percent_decode(body.as_bytes());
    let kind = kind.trim_matches(|c: char| c.is_ascii_whitespace());
    let (kind, body) = match without_base64(kind) {
        Some(k) => (k, base64(&body)?),
        None => (kind, body),
    };
    let mime = if kind.starts_with(';') {
        Mime::parse(&format!("text/plain{kind}"))
    } else {
        Mime::parse(kind)
    };
    let mime = mime.unwrap_or_else(|| Mime {
        kind: "text".into(),
        sub: "plain".into(),
        params: vec![("charset".into(), "US-ASCII".into())],
    });
    Some((mime, body))
}
/// What stands before `; base64`, when it ends in that.
fn without_base64(kind: &str) -> Option<&str> {
    let cut = kind.len().checked_sub(6)?;
    let end = kind.get(cut..)?;
    if !end.eq_ignore_ascii_case("base64") {
        return None;
    }
    kind[..cut].trim_end_matches(' ').strip_suffix(';')
}
/// Base64 the forgiving way: spaces are skipped and the end may be left open.
pub fn base64(s: &[u8]) -> Option<Vec<u8>> {
    let mut s: Vec<u8> = s
        .iter()
        .copied()
        .filter(|b| !matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0c))
        .collect();
    if s.len() % 4 == 0 {
        for _ in 0..2 {
            if s.last() == Some(&b'=') {
                s.pop();
            }
        }
    }
    if s.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() / 4 * 3 + 2);
    let (mut bits, mut n) = (0u32, 0);
    for b in s {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(v);
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    Some(out)
}
