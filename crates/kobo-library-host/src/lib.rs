//! Offline libraries and manuals, made on the computer and read on the
//! reader a slice at a time.
//!
//! Reference reads the two kinds of file this crate makes: a library, from a
//! Kiwix ZIM file, and a manual, from a folder of HTML documentation. The
//! computer does all of the hard work once. The reader has one slow core and a
//! quarter of a gigabyte for everything, so it never holds more of a pack than
//! the page being read, the titles beside the one being looked for, and a
//! small index over those.
//!
//! # The pack, version 1
//!
//! One file of at most 200 MB, `NAME.pack` for a library and `NAME.manual`
//! for a manual. Every number is 32 bits, little-endian, and counts bytes from
//! the start of the file. "Packed" means a zlib stream, whose own checksum is
//! what shows damage.
//!
//! ```text
//! header        96 bytes  "COBLIB1\n", version, length of the file,
//!                         8 parts as (offset, length), checksum, zeroes
//! article text            packed chunks, about 64 KB of text each
//! title blocks            packed, about 32 KB of text each
//! part 1  articles        16 bytes each: chunk, start, length, next
//! part 2  chunks          4 bytes each: where each chunk starts,
//!                         and one more for where the last one ends
//! part 3  title index     packed lines: offset, length, first place, key
//! part 4  contents        packed lines: depth, article, heading, title
//! part 0  facts           packed lines: key, value
//! part 5  pictures        8 bytes each: offset, length (0, 0 if left out)
//! picture files           JPEG, as they are
//! ```
//!
//! Parts 6 and 7 are kept for later and are empty. The columns of every
//! packed line are separated by tabs, and none of them can hold one.
//!
//! The checksum is FNV-1a over the 80 bytes before it.
//!
//! **Articles.** An article's record names a chunk and the bytes of its text
//! inside it, once unpacked: the title, a line break, and the page as HTML.
//! The page uses `h1` to `h6`, `p`, `br`, `ul`, `ol`, `li`, `dl`, `dt`, `dd`,
//! `blockquote`, `pre`, `table`, `tr`, `th`, `td`, `figcaption`, `img`, `hr`,
//! `a`, `b`, `i`, `sup`, `sub`, `small`, `span` for a name alone, and
//! `MathML`. An article too long for one record goes on in the one its `next`
//! names; those records come after every article, so zero means there is none.
//!
//! **Links.** `href="@12#uses"` is the heading `uses` of article 12, and
//! `src="@3"` is picture 3. An address with `https://` is a site outside.
//!
//! **Titles.** Each line is an article, a heading in it or nothing, a context
//! or nothing, and the title. They are sorted by [`pack::fold`] of the title,
//! which drops case, accents and marks, so that a reader finds one by typing
//! its first letters plainly. A line with a heading is a place in an article.
//! One without a heading but with a context is another name for the article
//! the context gives.
//!
//! **Contents.** Only a manual has them, and having them is what makes a pack
//! one, whatever its file is called. A line with no article is a name
//! over the lines under it.

pub mod pack;

#[cfg(feature = "convert")]
mod clean;
#[cfg(feature = "convert")]
mod folder;
#[cfg(feature = "convert")]
mod from_zim;
#[cfg(feature = "convert")]
mod markup;
#[cfg(feature = "convert")]
mod page;
#[cfg(feature = "convert")]
mod pictures;
#[cfg(feature = "convert")]
mod tree;
#[cfg(feature = "convert")]
mod writer;
#[cfg(feature = "convert")]
mod zim;

#[cfg(feature = "reader")]
pub mod reader;

#[cfg(feature = "convert")]
pub use convert::{convert_html_folder, convert_zim, convert_zim_saying, Produced};

#[cfg(feature = "convert")]
mod convert {
    use std::path::{Path, PathBuf};

    /// A pack that was made.
    #[derive(Clone, Debug, Eq, PartialEq)]
    pub struct Produced {
        pub file: PathBuf,
        /// What the library calls itself.
        pub title: String,
        /// The kind of file it is sent as.
        pub kind: String,
        /// How many articles or pages it holds.
        pub entries: usize,
    }

    /// Makes a pack from a Kiwix ZIM file.
    ///
    /// `out` is the file to write when it ends in `.pack`, and otherwise the
    /// folder to write it in, under the input's own name. The file of a manual
    /// ends in `.manual` in the same way.
    ///
    /// # Errors
    ///
    /// Says what was wrong with the file, or why the pack could not be
    /// written, in words to show the owner as they are.
    pub fn convert_zim(input: &Path, out: &Path) -> Result<Produced, String> {
        convert_zim_saying(input, out, &mut |_, _| {})
    }

    /// The same, telling `say` how many articles are done, out of how many.
    ///
    /// A large library takes minutes, and a command that says nothing for
    /// minutes looks stopped.
    ///
    /// # Errors
    ///
    /// As [`convert_zim`].
    pub fn convert_zim_saying(
        input: &Path,
        out: &Path,
        say: &mut dyn FnMut(usize, usize),
    ) -> Result<Produced, String> {
        crate::from_zim::convert(input, out, say)
    }

    /// Makes a pack from a folder of HTML documentation, as mdBook, Sphinx or
    /// any other generator leaves it.
    ///
    /// # Errors
    ///
    /// Says what is missing from the folder, or why the pack could not be
    /// written.
    pub fn convert_html_folder(input: &Path, out: &Path) -> Result<Produced, String> {
        crate::folder::convert(input, out)
    }
}
