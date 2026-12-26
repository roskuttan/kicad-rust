//! Reads the pins and the package of a part out of its data sheet.

mod page;
pub mod part;
pub mod pinout;
pub mod pins;
pub mod table;

pub use page::{NotAPdf, Page, Rule, Word, read};
