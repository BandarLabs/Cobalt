//! Which encoding a page is written in, going by its first bytes and by what
//! the server says.

use encoding_rs::{Decoder, Encoding, UTF_16BE, UTF_16LE, UTF_8, WINDOWS_1252, X_USER_DEFINED};

/// So many bytes at the start of a page are searched for the name of its
/// encoding.
const SEARCHED: usize = 1024;

/// Turns the bytes of a page into text as they come.
#[derive(Default)]
pub struct Bytes {
    /// What the server calls the encoding.
    pub label: Option<String>,
    pub xml: bool,
    /// What it is when neither the server nor the page says. Without this it is
    /// guessed.
    pub usual: Option<&'static Encoding>,
    search: Search,
    /// The first bytes, until there are enough to tell.
    held: Vec<u8>,
    decoder: Option<Decoder>,
}
impl Bytes {
    /// The encoding, once it is known.
    pub fn name(&self) -> Option<&'static str> {
        self.decoder.as_ref().map(|d| d.encoding().name())
    }
    /// More bytes came. Gives the text in them, and the encoding when it has
    /// just been found out. With `last`, no more will come.
    pub fn read(&mut self, bytes: &[u8], last: bool) -> (String, Option<&'static Encoding>) {
        let mut found = None;
        let held;
        let bytes = if self.decoder.is_none() {
            self.held.extend_from_slice(bytes);
            if self.held.len() < 3 && !last {
                return (String::new(), None);
            }
            let known = known(&self.held, self.label.as_deref());
            let e = match known {
                Some(e) => e,
                None if self.held.len() < SEARCHED && !last => return (String::new(), None),
                None => match said(&self.held, self.xml, last, &mut self.search) {
                    Found::Encoding(e) => e,
                    Found::More if !last => return (String::new(), None),
                    _ => self.usual.unwrap_or_else(|| guess(&self.held)),
                },
            };
            held = std::mem::take(&mut self.held);
            found = Some(e);
            self.decoder = Some(e.new_decoder());
            &held[..]
        } else {
            bytes
        };
        let mut out = String::new();
        if let Some(d) = &mut self.decoder {
            let room = d.max_utf8_buffer_length(bytes.len());
            out.reserve(room.unwrap_or(bytes.len() * 3 + 16));
            let mut from = 0;
            loop {
                let (result, read, _) = d.decode_to_string(&bytes[from..], &mut out, last);
                from += read;
                if result == encoding_rs::CoderResult::InputEmpty {
                    break;
                }
                out.reserve(64);
            }
        }
        (out, found)
    }
}

/// The encoding named in the type a server gives, such as
/// `text/html; charset=utf-8`.
pub fn of_type(content_type: &str) -> Option<String> {
    let lower = content_type.to_ascii_lowercase();
    let own = crate::script::essence(&lower);
    if matches!(&*own, "application/json" | "text/json") || own.ends_with("+json") {
        // It has only one, whatever the server says.
        return Some("utf-8".into());
    }
    let at = lower.split(';').skip(1).find_map(|p| {
        let value = p.trim().strip_prefix("charset")?;
        value.trim_start().strip_prefix('=')
    })?;
    let label = at.trim().trim_matches(['"', '\'']).trim();
    (!label.is_empty()).then(|| label.to_string())
}

/// The encoding of text that is all there. `usual` is what it is when nobody
/// says.
pub fn encoding_of(
    bytes: &[u8],
    label: Option<&str>,
    xml: bool,
    usual: Option<&'static Encoding>,
) -> &'static Encoding {
    let known = known(bytes, label);
    known.unwrap_or_else(|| match said(bytes, xml, true, &mut Search::default()) {
        Found::Encoding(e) => e,
        _ => usual.unwrap_or_else(|| guess(bytes)),
    })
}
/// What the first bytes or the server say, which needs no search.
fn known(bytes: &[u8], label: Option<&str>) -> Option<&'static Encoding> {
    let mark = Encoding::for_bom(bytes).map(|(e, _)| e);
    mark.or_else(|| Encoding::for_label(label?.as_bytes()))
}
/// What the page itself says. With `last`, no more of it will come.
fn said(bytes: &[u8], xml: bool, last: bool, search: &mut Search) -> Found {
    // A declaration counts however long it is, as nothing comes before it.
    let start = &bytes[..bytes.len().min(LONGEST)];
    let declared = of_declaration(start);
    if let Some(e) = declared.filter(|_| xml || !start.starts_with(b"<?xml")) {
        return Found::Encoding(e);
    }
    let goes_on = start.starts_with(b"<?xml") && !start.contains(&b'>');
    if goes_on && start.len() < LONGEST {
        return Found::More;
    }
    if xml {
        return Found::Encoding(UTF_8);
    }
    // In HTML it only counts where no tag says otherwise.
    match search.go(bytes) {
        Found::Encoding(e) => Found::Encoding(e),
        Found::More if !last => Found::More,
        _ => declared.map_or(Found::Nothing, Found::Encoding),
    }
}
/// Text that is good UTF-8 is hardly ever anything else.
fn guess(bytes: &[u8]) -> &'static Encoding {
    let good = match std::str::from_utf8(bytes) {
        Ok(_) => true,
        // The last letter may have been cut in two.
        Err(e) => e.error_len().is_none() && bytes.len() >= SEARCHED,
    };
    if good {
        UTF_8
    } else {
        WINDOWS_1252
    }
}

/// `<?xml version="1.0" encoding="..."?>`, which counts in HTML too.
fn of_declaration(b: &[u8]) -> Option<&'static Encoding> {
    if b.starts_with(&[0x3C, 0, 0x3F, 0, 0x78, 0]) {
        return Some(UTF_16LE);
    }
    if b.starts_with(&[0, 0x3C, 0, 0x3F, 0, 0x78]) {
        return Some(UTF_16BE);
    }
    if !b.starts_with(b"<?xml") {
        return None;
    }
    let end = b.iter().position(|&c| c == b'>')?;
    let head = &b[..end];
    let at = find(head, b"encoding")? + 8;
    let mut rest = head[at..].iter().copied().skip_while(|&c| c <= b' ');
    if rest.next() != Some(b'=') {
        return None;
    }
    let mut rest = rest.skip_while(|&c| c <= b' ');
    let quote = rest.next().filter(|&c| c == b'"' || c == b'\'')?;
    let name: Vec<u8> = rest.take_while(|&c| c != quote).collect();
    if name.iter().any(|&c| c <= b' ') {
        return None;
    }
    readable(Encoding::for_label(&name)?)
}
/// Text whose encoding was read off it as if each letter were one byte is not
/// in one that takes two.
fn readable(e: &'static Encoding) -> Option<&'static Encoding> {
    if e == UTF_16LE || e == UTF_16BE {
        return Some(UTF_8);
    }
    Some(e)
}
fn find(b: &[u8], what: &[u8]) -> Option<usize> {
    b.windows(what.len()).position(|w| w == what)
}

/// Looks for the `meta` that names the encoding, "prescan a byte stream to
/// determine its encoding". It stops at so many bytes only when the head of the
/// page has ended by then, because some write long scripts and styles in front
/// of it. What stands in those is not a tag.
#[derive(Default)]
struct Search {
    at: usize,
    /// The element whose end is looked for, as nothing in it is a tag.
    inside: Option<&'static [u8]>,
    past_head: bool,
    in_drawing: bool,
}
enum Found {
    Encoding(&'static Encoding),
    Nothing,
    /// It may come in what is not there yet.
    More,
}
impl Search {
    fn go(&mut self, b: &[u8]) -> Found {
        loop {
            if self.past_head && self.at >= SEARCHED || self.at >= LONGEST {
                return Found::Nothing;
            }
            let rest = &b[self.at.min(b.len())..];
            if let Some(name) = self.inside {
                let ends = |w: &[u8]| w[..2] == *b"</" && w[2..].eq_ignore_ascii_case(name);
                let long = name.len() + 2;
                let Some(end) = rest.windows(long).position(ends) else {
                    self.at += (rest.len() + 1).saturating_sub(long);
                    return Found::More;
                };
                self.at += end;
                self.inside = None;
                continue;
            }
            let Some(tag) = rest.iter().position(|&c| c == b'<') else {
                self.at += rest.len();
                return Found::More;
            };
            self.at += tag;
            if self.past_head && self.at >= SEARCHED {
                return Found::Nothing;
            }
            let rest = &rest[tag..];
            let until = |what: &[u8], from: usize| {
                let end = rest.get(from..).and_then(|r| find(r, what));
                end.map(|e| from + e + what.len())
            };
            let next = rest.get(1).copied().unwrap_or(0);
            let end = if rest.starts_with(b"<!--") {
                // "<!-->" is a whole comment.
                until(b"-->", 2)
            } else if self.in_drawing && rest.starts_with(b"<![CDATA[") {
                until(b"]]>", 9)
            } else if next.is_ascii_alphabetic() || next == b'/' {
                match self.tag(b) {
                    Some(Some(e)) => return Found::Encoding(e),
                    Some(None) => continue,
                    None => None,
                }
            } else if matches!(next, b'!' | b'?') {
                until(b">", 1)
            } else {
                Some(1)
            };
            match end {
                Some(end) if rest.len() > 1 => self.at += end,
                _ => return Found::More,
            }
        }
    }
    /// Reads the tag that begins here, and goes behind it. `None` when it is
    /// not all there.
    fn tag(&mut self, b: &[u8]) -> Option<Option<&'static Encoding>> {
        let rest = &b[self.at..];
        let long = rest.iter().position(|&c| c <= b' ' || c == b'>');
        // The name may end in a slash.
        let whole = &rest[1..long?];
        let slash = whole.iter().skip(1).position(|&c| c == b'/');
        let name = whole[..slash.map_or(whole.len(), |s| s + 1)].to_ascii_lowercase();
        let mut attrs = Attrs {
            b,
            at: self.at + 1 + name.len(),
        };
        let found = match &name[..] {
            b"meta" => of_meta_tag(&mut attrs),
            _ => None,
        };
        while attrs.next().is_some() {}
        if found.is_none() && attrs.at >= b.len() {
            return None;
        }
        self.at = attrs.at;
        self.inside = RAW.iter().copied().find(|r| **r == name[..]);
        self.in_drawing |= matches!(&name[..], b"svg" | b"math");
        let in_head = self.inside.is_some() || OF_HEAD.contains(&&name[..]);
        let ends = name.strip_prefix(b"/");
        let ends_raw = ends.is_some_and(|n| RAW.contains(&n));
        self.past_head |= !in_head && !ends_raw;
        Some(found)
    }
}
/// So much of a page is held back at most while its head goes on.
const LONGEST: usize = 1 << 16;
const RAW: &[&[u8]] = &[b"script", b"style", b"title", b"noscript"];
const OF_HEAD: &[&[u8]] = &[b"html", b"head", b"meta", b"link", b"base"];
fn of_meta_tag(attrs: &mut Attrs<'_>) -> Option<&'static Encoding> {
    let (mut pragma, mut needs_pragma, mut found) = (false, false, None);
    let mut seen: Vec<Vec<u8>> = Vec::new();
    for (name, value) in attrs.by_ref() {
        if seen.contains(&name) {
            continue;
        }
        let value = spelled_out(value);
        match &name[..] {
            b"http-equiv" => pragma = value == b"content-type",
            b"content" if found.is_none() => {
                if let Some(e) = of_content(&value) {
                    found = Some(e);
                    needs_pragma = true;
                }
            }
            b"charset" => {
                found = Encoding::for_label(&value);
                needs_pragma = false;
            }
            _ => {}
        }
        seen.push(name);
    }
    let e = found.filter(|_| !needs_pragma || pragma)?;
    if e == X_USER_DEFINED {
        // It is a way for scripts to get at bytes, and no page is written in it.
        return Some(WINDOWS_1252);
    }
    readable(e)
}
/// A value where letters may be written as numbers. A page that is found to be
/// in another encoding only once such a value has been read would have to be
/// read all over again, so that is seen to here. Names of encodings have nothing
/// but letters of ASCII in them.
fn spelled_out(value: Vec<u8>) -> Vec<u8> {
    if find(&value, b"&#").is_none() {
        return value;
    }
    let mut out = Vec::with_capacity(value.len());
    let mut rest = &value[..];
    while let Some((&first, more)) = rest.split_first() {
        if let Some((c, after)) = more
            .strip_prefix(b"#")
            .filter(|_| first == b'&')
            .and_then(letter)
        {
            out.push(c.to_ascii_lowercase());
            rest = after;
        } else {
            out.push(first);
            rest = more;
        }
    }
    out
}
/// The letter with the number that stands here, and what follows it.
fn letter(b: &[u8]) -> Option<(u8, &[u8])> {
    let (base, digits) = match b.strip_prefix(b"x") {
        Some(rest) => (16, rest),
        None => (10, b),
    };
    let is_digit = |c: &u8| char::from(*c).is_digit(base);
    let long = digits.iter().take_while(|c| is_digit(c)).count();
    let (number, rest) = digits.split_at(long);
    let number = std::str::from_utf8(number).ok()?;
    let c = u32::from_str_radix(number, base).ok()?;
    let c = u8::try_from(c).ok().filter(|c| c.is_ascii() && *c != 0)?;
    Some((c, rest.strip_prefix(b";").unwrap_or(rest)))
}
/// The encoding in the `content` of a `meta`.
fn of_content(value: &[u8]) -> Option<&'static Encoding> {
    let mut at = 0;
    loop {
        at += find(&value[at..], b"charset")? + 7;
        let space = |at: &mut usize| {
            while value.get(*at).is_some_and(|&c| c <= b' ') {
                *at += 1;
            }
        };
        space(&mut at);
        if value.get(at) != Some(&b'=') {
            continue;
        }
        at += 1;
        space(&mut at);
        let rest = &value[at..];
        let name = match rest.first()? {
            q @ (b'"' | b'\'') => {
                let end = rest[1..].iter().position(|c| c == q)?;
                &rest[1..=end]
            }
            _ => {
                let end = rest.iter().position(|&c| c <= b' ' || c == b';');
                &rest[..end.unwrap_or(rest.len())]
            }
        };
        return Encoding::for_label(name);
    }
}
/// The attributes of a tag, in small letters.
struct Attrs<'a> {
    b: &'a [u8],
    at: usize,
}
impl Attrs<'_> {
    fn peek(&self) -> Option<u8> {
        self.b.get(self.at).copied()
    }
    fn space(&mut self) {
        while self.peek().is_some_and(|c| c <= b' ') {
            self.at += 1;
        }
    }
}
impl Iterator for Attrs<'_> {
    type Item = (Vec<u8>, Vec<u8>);
    fn next(&mut self) -> Option<Self::Item> {
        while self.peek().is_some_and(|c| c <= b' ' || c == b'/') {
            self.at += 1;
        }
        let (mut name, mut value) = (Vec::new(), Vec::new());
        while let Some(c) = self.peek() {
            let ends = (c == b'=' && !name.is_empty()) || c <= b' ' || c == b'/' || c == b'>';
            if ends {
                break;
            }
            name.push(c.to_ascii_lowercase());
            self.at += 1;
        }
        if name.is_empty() {
            return None;
        }
        self.space();
        if self.peek() != Some(b'=') {
            return Some((name, value));
        }
        self.at += 1;
        self.space();
        let quote = self.peek().filter(|&c| c == b'"' || c == b'\'');
        if quote.is_some() {
            self.at += 1;
        }
        while let Some(c) = self.peek() {
            let ends = match quote {
                Some(q) => c == q,
                None => c <= b' ' || c == b'>',
            };
            if ends {
                self.at += usize::from(quote.is_some());
                break;
            }
            value.push(c.to_ascii_lowercase());
            self.at += 1;
        }
        Some((name, value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(text: &str) -> &'static str {
        encoding_of(text.as_bytes(), None, false, None).name()
    }

    #[test]
    fn the_encoding_is_read_from_the_first_meta_that_names_one() {
        assert_eq!(name("<meta charset=koi8-r>"), "KOI8-R");
        assert_eq!(name("<!-- <meta charset=koi8-r> --><p title='>'>"), "UTF-8");
        assert_eq!(
            name("<!DOCTYPE html><META\nCHARSET = 'greek' >"),
            "ISO-8859-7"
        );
        let both = "<meta content='text/html; charset=big5' http-equiv=Content-Type>";
        assert_eq!(name(both), "Big5");
        assert_eq!(name("<meta content='text/html; charset=big5'>"), "UTF-8");
        assert_eq!(name("<a title='<meta charset=big5>'>"), "UTF-8");
        assert_eq!(name("<?xml version='1.0' encoding='euc-kr'?>"), "EUC-KR");
        assert_eq!(name("<meta charset=utf-16>"), "UTF-8");
        assert_eq!(name("<meta charset=x-user-defined>"), "windows-1252");
    }
    #[test]
    fn an_encoding_may_be_named_with_letters_that_are_written_as_numbers() {
        assert_eq!(name("<meta charset='&#119;indows-1251'>"), "windows-1251");
        assert_eq!(name("<meta charset='&#x4B;oi8-r'>"), "KOI8-R");
        assert_eq!(name("<meta charset='&#0;big5'>"), "UTF-8");
    }
    #[test]
    fn a_long_declaration_is_read_to_its_end() {
        let long = " ".repeat(2000);
        let page = format!("<?xml version='1.0'{long} encoding='windows-1251'?><p>");
        assert_eq!(name(&page), "windows-1251");
    }
    #[test]
    fn a_tag_that_names_an_encoding_beats_the_declaration_in_front_of_it() {
        let declared = "<?xml version='1.0' encoding='windows-1251'?>";
        let page = format!("{declared}<meta charset=windows-1253><p>");
        assert_eq!(name(&page), "windows-1253");
        let xml = encoding_of(page.as_bytes(), None, true, None);
        assert_eq!(xml.name(), "windows-1251");
        assert_eq!(name(&format!("{declared}<p>")), "windows-1251");
    }
    #[test]
    fn a_mark_in_the_bytes_beats_the_server_which_beats_the_page() {
        let page = b"\xEF\xBB\xBF<meta charset=big5>";
        assert_eq!(
            encoding_of(page, Some("koi8-r"), false, None).name(),
            "UTF-8"
        );
        assert_eq!(
            encoding_of(&page[3..], Some("koi8-r"), false, None).name(),
            "KOI8-R"
        );
        assert_eq!(
            encoding_of(b"caf\xE9", None, false, None).name(),
            "windows-1252"
        );
        assert_eq!(of_type("Text/HTML; Charset=\"Big5\"").unwrap(), "big5");
    }
    #[test]
    fn the_head_of_a_page_is_searched_to_its_end_and_not_what_only_looks_like_a_tag() {
        let long = " ".repeat(3000);
        let after = |head: &str| format!("<!DOCTYPE html><head>{head}<meta charset=big5>");
        assert_eq!(name(&after(&format!("<style>{long}</style>"))), "Big5");
        assert_eq!(
            name(&after(&format!("<script>'<p>{long}'</script>"))),
            "Big5"
        );
        assert_eq!(name(&after(&format!("<p>{long}"))), "UTF-8");
        assert_eq!(name("<title><meta charset=big5></title>"), "UTF-8");
        let mut b = Bytes::default();
        let text = after(&format!("<script>{long}</script>"));
        let mut found = None;
        for piece in text.as_bytes().chunks(7) {
            found = found.or(b.read(piece, false).1);
        }
        assert_eq!(found.map(|e| e.name()), Some("Big5"));
    }
    #[test]
    fn a_file_of_data_has_only_one_encoding_whatever_is_said_of_it() {
        for kind in ["application/json", "text/json;charset=big5", "a/b+JSON"] {
            assert_eq!(of_type(kind).as_deref(), Some("utf-8"), "{kind}");
        }
        assert_eq!(of_type("text/plain"), None);
    }
    #[test]
    fn a_letter_cut_in_two_by_the_network_is_read_whole() {
        let mut b = Bytes::default();
        let text = format!("<meta charset=utf-8>{}é", " ".repeat(2000));
        let bytes = text.as_bytes();
        let (first, found) = b.read(&bytes[..bytes.len() - 1], false);
        assert_eq!(found.map(|e| e.name()), Some("UTF-8"));
        let (second, _) = b.read(&bytes[bytes.len() - 1..], true);
        assert_eq!(first + &second, text);
    }
    #[test]
    fn old_pages_are_read_in_the_encoding_that_they_name() {
        let japanese = b"\x93\xFA\x96{\x8C\xEA\x82\xCC\x83y\x81[\x83W";
        let chinese = b"\xD6\xD0\xCE\xC4\xCD\xF8\xD2\xB3";
        let russian = b"\xCF\xF0\xE8\xE2\xE5\xF2";
        let read = |label: Option<&str>, head: &str, body: &[u8]| {
            let mut b = Bytes {
                label: label.and_then(of_type),
                ..Bytes::default()
            };
            let all = [head.as_bytes(), body].concat();
            // As the network brings it, in small parts.
            let mut out: String = all.chunks(5).map(|c| b.read(c, false).0).collect();
            out += &b.read(&[], true).0;
            out[head.len()..].to_owned()
        };
        let meta = |name: &str| format!("<!doctype html><meta charset={name}><p>");
        assert_eq!(read(None, &meta("shift_jis"), japanese), "日本語のページ");
        assert_eq!(read(None, &meta("gb2312"), chinese), "中文网页");
        assert_eq!(read(None, &meta("windows-1251"), russian), "Привет");
        let equiv =
            "<html><head><meta http-equiv=Content-Type content='text/html; charset=Shift_JIS'>";
        assert_eq!(read(None, equiv, japanese), "日本語のページ");
        let server = "text/html; charset=windows-1251";
        assert_eq!(read(Some(server), "<p>", russian), "Привет");
        assert_eq!(read(Some(server), &meta("utf-8"), russian), "Привет");
    }
    #[test]
    fn a_mark_at_the_start_names_the_encoding_and_is_not_shown() {
        let all = |bytes: &[u8]| {
            let mut b = Bytes::default();
            b.read(bytes, true).0
        };
        assert_eq!(all(b"\xEF\xBB\xBF<p>\xD0\x96"), "<p>Ж");
        assert_eq!(all(b"\xFF\xFE<\0p\0>\0\x16\x04"), "<p>Ж");
        assert_eq!(all(b"\xFE\xFF\0<\0p\0>\x04\x16"), "<p>Ж");
        // Without any statement good UTF-8 is that, and the rest is as in the
        // west of Europe.
        assert_eq!(all("<p>Ж".as_bytes()), "<p>Ж");
        assert_eq!(all(b"<p>caf\xE9"), "<p>caf\u{e9}");
    }
}
