//! The translations an application brings with it.
//!
//! They sit inside its program, behind a mark the runtime looks for. A
//! package holds one manifest and one program and every runtime refuses
//! anything more, so a file of their own beside the program would have kept
//! the application off every reader that had not been updated yet. A runtime
//! that knows nothing of the mark runs the program as before, in English.
use super::Language;

/// The most an application may bring. The largest table today is an eighth of
/// this, and the runtime keeps one for every application that is open.
pub const MOST_BYTES: usize = 1024 * 1024;

const MARK: [u8; 16] = *b"\x01COBALT-WORDS-1\n";
const LENGTH: usize = 8;

/// A table with the mark in front of it, as it lies in the program.
///
/// Made by `kobo_sdk::words!`. The mark, the length and the table have to
/// follow one another in memory, which is what `repr(C)` is for.
#[repr(C)]
pub struct Carried<const N: usize> {
    mark: [u8; 16],
    length: [u8; LENGTH],
    table: [u8; N],
}

impl<const N: usize> Carried<N> {
    /// # Panics
    /// While the application is being compiled, for a table over
    /// [`MOST_BYTES`].
    #[must_use]
    pub const fn new(table: &[u8; N]) -> Self {
        assert!(N <= MOST_BYTES, "the translations are over 1 MiB");
        Self {
            mark: MARK,
            length: (N as u64).to_le_bytes(),
            table: *table,
        }
    }

    /// The table as text, or nothing when it is not UTF-8.
    #[must_use]
    pub fn table(&self) -> &str {
        std::str::from_utf8(&self.table).unwrap_or_default()
    }
}

/// The table a program carries, if it carries one.
///
/// The program is anybody's, so a mark followed by nonsense is passed over
/// rather than believed.
#[must_use]
pub fn find(program: &[u8]) -> Option<&str> {
    let mut from = 0;
    while let Some(at) = program[from..].iter().position(|byte| *byte == MARK[0]) {
        let start = from + at;
        from = start + 1;
        let Some(rest) = program[start..].strip_prefix(&MARK) else {
            continue;
        };
        let Some((length, rest)) = rest.split_first_chunk::<LENGTH>() else {
            continue;
        };
        let table = usize::try_from(u64::from_le_bytes(*length))
            .ok()
            .filter(|length| *length <= MOST_BYTES)
            .and_then(|length| rest.get(..length))
            .and_then(|table| std::str::from_utf8(table).ok());
        if let Some(table) = table.filter(|table| column(table, Language::ENGLISH) == Some(0)) {
            return Some(table);
        }
    }
    None
}

/// Which column of `table` holds `language`.
///
/// The first line names the languages, so an application may bring only the
/// ones it has, in any order after English, and a language Cobalt learns
/// later does not make an older table wrong.
#[must_use]
pub fn column(table: &str, language: Language) -> Option<usize> {
    table
        .lines()
        .next()?
        .split('\t')
        .position(|tag| tag == language.tag())
}

/// Every message in `table` beside its wording in `column`. A row without
/// that column is left out, so its message stays in English.
pub fn rows(table: &str, column: usize) -> impl Iterator<Item = (&str, &str)> {
    table.lines().skip(1).filter_map(move |row| {
        let key = row.split('\t').next()?;
        let text = row.split('\t').nth(column)?;
        (!key.is_empty() && !text.is_empty()).then_some((key, text))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &[u8] = "en\tfr\tde\nOpen\tOuvrir\tÖffnen\nClose\tFermer\n".as_bytes();
    static WORDS: Carried<{ TABLE.len() }> = Carried::new(match TABLE.first_chunk() {
        Some(table) => table,
        None => panic!("the whole table"),
    });

    fn program(parts: &[&[u8]]) -> Vec<u8> {
        parts.concat()
    }

    fn marked(length: u64, table: &[u8]) -> Vec<u8> {
        program(&[&MARK, &length.to_le_bytes(), table])
    }

    #[test]
    fn a_table_is_found_wherever_it_lies_in_the_program() {
        let carried = marked(TABLE.len() as u64, TABLE);
        for before in [&b""[..], b"\x7fELF\x01\x01", &MARK] {
            let program = program(&[before, &carried, b"\x01COBALT and more"]);
            assert_eq!(find(&program), Some(WORDS.table()));
        }
        assert_eq!(find(b"\x7fELF, and an application without one"), None);
    }

    #[test]
    fn nonsense_behind_the_mark_is_passed_over() {
        for broken in [
            marked(TABLE.len() as u64 + 4096, TABLE),
            marked(u64::MAX, TABLE),
            marked(3, &[0xff, 0xfe, 0xfd]),
            marked(4, b"Open"),
            marked(0, b""),
            MARK.to_vec(),
        ] {
            assert_eq!(find(&broken), None);
            let then = program(&[&broken, &marked(TABLE.len() as u64, TABLE)]);
            assert_eq!(find(&then), Some(WORDS.table()));
        }
    }

    #[test]
    fn columns_go_by_the_first_line_and_a_missing_word_is_left_out() {
        let table = WORDS.table();
        let language = |tag| Language::find(tag).expect("a language of ours");
        let german = column(table, language("de")).expect("German is there");
        assert_eq!(
            rows(table, german).collect::<Vec<_>>(),
            [("Open", "Öffnen")]
        );
        assert_eq!(column(table, language("tr")), None);
    }
}
