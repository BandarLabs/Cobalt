//! Texts with a dictionary entry behind each word.
//!
//! The runtime sets prose for every other application, and this crate would
//! leave it to do so if it could. It cannot set a reading above a kanji, it
//! cannot set a column down the page, its face for Japanese holds the Chinese
//! shapes of the characters, and a paragraph of its own may carry sixteen
//! links where a page of a story has three hundred words. So a page is set
//! here, drawn as pictures the runtime shows, and cut so that each word on it
//! can be tapped.
//!
//! * [`Faces`] holds the typefaces an application brings and the letters it
//!   has drawn with them.
//! * [`Paragraph`] is a piece of text with its readings and its words.
//! * [`Book`] breaks paragraphs into lines and pages for one [`Setting`].
//! * [`Setting::strips`] cuts a page into pictures, each short enough for the
//!   runtime to reverse on a dark page as it reverses its own text.
//! * [`Leaf`] is the open page: it redraws the pictures that change and says
//!   what a tap fell on.
//! * [`card`] sets the entry shown under, or over, the page.

mod card;
mod face;
mod leaf;
mod lines;
mod page;
mod sheet;
pub mod show;
mod text;

pub use card::{card, card_of_parts, entry_line, least, Card, CardFaces, Sense};
pub use face::Faces;
pub use leaf::{CardPlace, Laid, Leaf, Touch};
pub use lines::{Book, Line, Setting, Way};
pub use page::{Mark, Marks, Spot, Strip, StripShape};
pub use sheet::Sheet;
pub use text::{Kind, Paragraph, Ruby, Word};

/// Marks that turn on their side or move within their square when the text
/// runs down the page. A typeface made for this crate keeps their upright
/// forms from U+E000 on, in this order; `apps/japanesereader/make/make.py`
/// writes them there and has the same list.
pub const UPRIGHT: &str = "、。，．ー―…‥「」『』（）〔〕［］｛｝〈〉《》【】：；～〜＝－ぁぃぅぇぉっゃゅょゎァィゥェォッャュョヮヵヶ";
