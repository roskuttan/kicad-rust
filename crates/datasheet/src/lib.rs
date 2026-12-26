//! Reads the pins and the package of a part out of its data sheet.

pub mod balls;
pub mod book;
pub mod ecad;
pub mod electrical;
pub mod ends;
pub mod facts;
pub mod jeita;
pub mod labels;
pub mod legend;
pub mod make;
pub mod outline;
mod page;
pub mod part;
pub mod pinout;
pub mod pins;
pub mod sgmicro;
pub mod sold;
mod power;
pub mod standard;
pub mod table;
pub mod truth;

pub use page::{NotAPdf, Page, Rule, Word, read};

#[cfg(test)]
mod tests;
