//! PDFs, read as something that flows.

pub mod layout;
pub mod papers;
mod poppler;
pub mod reader;
pub mod wrapping;

pub use papers::{Fetch, Paper, Papers};
pub use poppler::{about, is_here};
pub use reader::{page_in_view, Made, Reader};
