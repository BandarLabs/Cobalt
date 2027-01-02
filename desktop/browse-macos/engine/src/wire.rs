//! What the processes say to each other over their pipes.
//!
//! One message is its length, a letter for what it is, the number of a tab and
//! a list of fields. A page is not trusted, so whoever reads never believes a
//! length before there is a limit on it.

use std::io::{self, Read, Write};

/// No message is longer. A frame of a large window has about 30 MB.
const MOST: usize = 128 << 20;
/// Four go to each of the files that somebody picks at once.
pub const MOST_FIELDS: usize = 1 << 16;

#[derive(Clone, Default)]
pub struct Msg {
    pub kind: u8,
    pub tab: u32,
    pub fields: Vec<Vec<u8>>,
}
// Messages can contain keystrokes and passwords. Never dump their payloads.
impl std::fmt::Debug for Msg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Msg")
            .field("kind", &self.kind)
            .field("tab", &self.tab)
            .field("fields", &self.fields.len())
            .finish()
    }
}
impl Msg {
    pub fn new(kind: u8, tab: u32) -> Msg {
        Msg {
            kind,
            tab,
            fields: Vec::new(),
        }
    }
    pub fn with(mut self, field: impl Into<Vec<u8>>) -> Msg {
        self.fields.push(field.into());
        self
    }
    pub fn num(self, n: impl ToString) -> Msg {
        self.with(n.to_string())
    }
    pub fn text(&self, at: usize) -> String {
        String::from_utf8_lossy(self.bytes(at)).into_owned()
    }
    pub fn bytes(&self, at: usize) -> &[u8] {
        self.fields.get(at).map_or(&[], |f| f)
    }
    pub fn get<T: std::str::FromStr + Default>(&self, at: usize) -> T {
        self.text(at).parse().unwrap_or_default()
    }
    /// Pairs from this field on to the end.
    pub fn pairs(&self, from: usize) -> Vec<(String, String)> {
        let rest = self.fields.get(from..).unwrap_or(&[]);
        let text = |b: &Vec<u8>| String::from_utf8_lossy(b).into_owned();
        rest.chunks_exact(2)
            .map(|p| (text(&p[0]), text(&p[1])))
            .collect()
    }
    pub fn send(&self, out: &mut impl Write) -> io::Result<()> {
        self.prefix(out, None)?;
        out.flush()
    }
    /// Write the fields and, for a detached final field, only its length.
    /// The caller owns the rest and must write it before the next message.
    pub fn prefix(&self, out: &mut impl Write, tail: Option<usize>) -> io::Result<()> {
        let size: usize =
            5 + self.fields.iter().map(|f| f.len() + 4).sum::<usize>() + tail.map_or(0, |n| n + 4);
        let mut head = Vec::with_capacity(9);
        head.extend((size as u32).to_be_bytes());
        head.push(self.kind);
        head.extend(self.tab.to_be_bytes());
        out.write_all(&head)?;
        for f in &self.fields {
            out.write_all(&(f.len() as u32).to_be_bytes())?;
            out.write_all(f)?;
        }
        if let Some(n) = tail {
            out.write_all(&(n as u32).to_be_bytes())?;
        }
        Ok(())
    }
    pub fn read(from: &mut impl Read) -> io::Result<Msg> {
        let bad = || io::Error::from(io::ErrorKind::InvalidData);
        let mut four = [0; 4];
        from.read_exact(&mut four)?;
        let mut left = u32::from_be_bytes(four) as usize;
        if !(5..=MOST).contains(&left) {
            return Err(bad());
        }
        let mut kind = [0];
        from.read_exact(&mut kind)?;
        from.read_exact(&mut four)?;
        left -= 5;
        let mut m = Msg::new(kind[0], u32::from_be_bytes(four));
        while left > 0 {
            if left < 4 || m.fields.len() == MOST_FIELDS {
                return Err(bad());
            }
            from.read_exact(&mut four)?;
            let size = u32::from_be_bytes(four) as usize;
            left -= 4;
            if size > left {
                return Err(bad());
            }
            let mut field = vec![0; size];
            from.read_exact(&mut field)?;
            left -= size;
            m.fields.push(field);
        }
        Ok(m)
    }
}

#[cfg(test)]
mod tests {
    use super::{Msg, MOST_FIELDS};

    #[test]
    fn as_many_files_as_the_window_lets_somebody_pick_are_read() {
        let of = |files: usize| {
            let mut m = Msg::new(b'j', 1).num(5);
            m.fields.resize(1 + files * 4, b"x".to_vec());
            let mut bytes = Vec::new();
            m.send(&mut bytes).expect("there is room");
            Msg::read(&mut &bytes[..]).map(|m| m.fields.len())
        };
        assert_eq!(of(1024).expect("they are few"), 4097);
        let most = (MOST_FIELDS - 1) / 4;
        assert_eq!(of(most).expect("as many as may be"), 1 + most * 4);
        assert!(of(most + 1).is_err());
    }
    #[test]
    fn a_message_comes_out_as_it_went_in() {
        let m = Msg::new(b'x', 7).with("one").num(2.5).with(vec![0, 255]);
        let mut bytes = Vec::new();
        m.send(&mut bytes).unwrap();
        let back = Msg::read(&mut &bytes[..]).unwrap();
        assert_eq!((back.kind, back.tab), (b'x', 7));
        assert_eq!(back.fields, m.fields);
    }

    #[test]
    fn lengths_that_lie_are_refused_before_any_room_is_made_for_them() {
        let huge = [255, 255, 255, 255, b'x', 0, 0, 0, 0];
        assert!(Msg::read(&mut &huge[..]).is_err());
        let inner = [0, 0, 0, 9, b'x', 0, 0, 0, 0, 0, 255, 255, 255];
        assert!(Msg::read(&mut &inner[..]).is_err());
        let short = [0, 0, 0, 7, b'x', 0, 0, 0, 0, 0, 0];
        assert!(Msg::read(&mut &short[..]).is_err());
    }
}
