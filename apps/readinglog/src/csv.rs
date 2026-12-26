//! Reads a CSV file as it arrives.
//!
//! A long reading history with its reviews is a few megabytes, and the shelf
//! hands it over in pieces. Reading each piece as it lands spreads the work
//! over those callbacks instead of stopping the screen for all of it at the
//! end, and keeps only the rows, not the file.

/// The most of one field that is kept, which holds the longest review either
/// service takes. Anything past it is read past, not taken for the next book.
const MAX_FIELD: usize = crate::reviews::MAX_REVIEW;
/// More columns than any export has. A line past this is not a book.
const MAX_FIELDS: usize = 64;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum State {
    /// Between fields, or inside one that is not quoted.
    #[default]
    Plain,
    Quoted,
    /// Just after a quote inside a quoted field: either the end of it or
    /// the first half of a doubled quote.
    MaybeEnd,
}

#[derive(Debug, Default)]
pub struct Csv {
    state: State,
    field: Vec<u8>,
    row: Vec<String>,
    separator: Option<u8>,
    started: bool,
}

impl Csv {
    /// A comma, or the semicolon a spreadsheet in much of Europe writes
    /// when the owner has opened and saved the file again.
    fn separator_of(first: &[u8]) -> u8 {
        let line = first
            .split(|byte| *byte == b'\n')
            .next()
            .unwrap_or_default();
        let count = |wanted: u8| line.split(|byte| *byte == wanted).count();
        if count(b';') > count(b',') {
            b';'
        } else {
            b','
        }
    }

    fn end_field(&mut self) {
        let bytes = std::mem::take(&mut self.field);
        if self.row.len() < MAX_FIELDS {
            self.row.push(String::from_utf8_lossy(&bytes).into_owned());
        }
    }

    fn end_row(&mut self, rows: &mut Vec<Vec<String>>) {
        self.end_field();
        let row = std::mem::take(&mut self.row);
        // An empty line is not a book with no title.
        if row.len() > 1 || row.first().is_some_and(|field| !field.trim().is_empty()) {
            rows.push(row);
        }
    }

    fn keep(&mut self, byte: u8) {
        if self.field.len() < MAX_FIELD {
            self.field.push(byte);
        }
    }

    /// Reads the next piece of the file and returns the rows it completed.
    pub fn feed(&mut self, piece: &[u8]) -> Vec<Vec<String>> {
        let mut rows = Vec::new();
        let piece = if self.started {
            piece
        } else {
            self.started = !piece.is_empty();
            piece.strip_prefix(b"\xef\xbb\xbf").unwrap_or(piece)
        };
        let separator = *self
            .separator
            .get_or_insert_with(|| Self::separator_of(piece));
        for &byte in piece {
            match self.state {
                State::Quoted if byte == b'"' => self.state = State::MaybeEnd,
                State::Quoted => self.keep(byte),
                State::MaybeEnd if byte == b'"' => {
                    self.keep(byte);
                    self.state = State::Quoted;
                }
                State::Plain | State::MaybeEnd => {
                    self.state = State::Plain;
                    if byte == separator {
                        self.end_field();
                    } else if byte == b'\n' {
                        self.end_row(&mut rows);
                    } else if byte == b'"' && self.field.is_empty() {
                        self.state = State::Quoted;
                    } else if byte != b'\r' {
                        self.keep(byte);
                    }
                }
            }
        }
        rows
    }

    /// The last row of a file that does not end with a new line.
    pub fn finish(&mut self) -> Vec<Vec<String>> {
        let mut rows = Vec::new();
        if !self.field.is_empty() || !self.row.is_empty() {
            self.end_row(&mut rows);
        }
        self.state = State::Plain;
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whole(text: &str, piece: usize) -> Vec<Vec<String>> {
        let mut csv = Csv::default();
        let mut rows = Vec::new();
        for piece in text.as_bytes().chunks(piece) {
            rows.extend(csv.feed(piece));
        }
        rows.extend(csv.finish());
        rows
    }

    #[test]
    fn a_file_reads_the_same_in_any_size_of_piece() {
        let text =
            "Title,Author,Note\r\n\"One, two\",Ána,\"He said \"\"no\"\"\nand left\"\r\n\r\nLast,B,";
        let expected = vec![
            vec!["Title", "Author", "Note"],
            vec!["One, two", "Ána", "He said \"no\"\nand left"],
            vec!["Last", "B", ""],
        ];
        // The first piece has to hold the heading, which is how the columns
        // are told apart. On the reader it is a quarter of a megabyte.
        for piece in [19, 20, 27, 64, 4096] {
            assert_eq!(whole(text, piece), expected, "{piece}");
        }
    }

    #[test]
    fn a_file_saved_again_with_semicolons_is_still_read() {
        assert_eq!(
            whole("\u{feff}Title;Author\nWar, peace;L\n", 4096),
            [["Title", "Author"], ["War, peace", "L"]]
        );
    }

    #[test]
    fn a_review_longer_than_is_kept_does_not_swallow_the_next_book() {
        let text = format!("A,B\n\"{}\",x\nNext,y\n", "long ".repeat(20_000));
        let rows = whole(&text, 5000);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1][0].len(), MAX_FIELD);
        assert_eq!(rows[2], ["Next", "y"]);
    }

    #[test]
    fn a_quote_that_is_never_closed_ends_with_the_file() {
        let rows = whole("A,B\n\"open,x\nNext,y\n", 4096);
        assert_eq!(rows.len(), 2);
    }
}
