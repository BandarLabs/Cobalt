//! Reading a feed, finding one from a site's address, and telling an article
//! it carries whole from a teaser for one.
//!
//! Two applications follow feeds: one keeps a shelf of them, and one draws a
//! short brief out of a few. What a feed says has to mean the same in both,
//! so it is read here and nowhere else.

pub mod discover;
pub mod feed;
pub mod head;
pub mod whole;
