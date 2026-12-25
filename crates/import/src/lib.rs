//! Designs from other programs. Every format has a crate that reads its files into the
//! [`Import`] below; this crate writes it as a KiCad project and checks the result.
//!
//! Nothing may get lost quietly. What has no place here goes into the [`Report`], in words that
//! people who know the other program understand.

pub mod board;
mod ids;
pub mod models;
mod motion;
pub mod outline;
mod report;
pub mod rules;
mod tidy;
mod write;

pub use board::Board;
pub use ids::id_from;
pub use models::Models;
pub use motion::{Sides, map_chain, map_geometry, same_geometry};
pub use report::{Level, Note, Report};
pub use rules::{NetClass, Rule, Rules, Severity};
pub use write::{Text as Writer, Written};

/// A design as it was read, before it is written anywhere.
#[derive(Clone, Debug, Default)]
pub struct Import {
    /// Becomes the name of the project and of its files.
    pub name: String,
    /// The program it comes from, such as "Altium Designer".
    pub source: String,
    pub board: Option<Board>,
    pub rules: Rules,
    /// 3D models: file name and content.
    pub models: Vec<(String, Vec<u8>)>,
    /// Texts can say `${NAME}` for these.
    pub variables: Vec<(String, String)>,
    /// Checks of KiCad, by its names, that are to be more or less strict than usual.
    pub severities: Vec<(String, Severity)>,
    pub report: Report,
}
