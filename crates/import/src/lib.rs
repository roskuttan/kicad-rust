//! Designs from other programs. Every format has a crate that reads its files into the
//! [`Import`] below; this crate writes it as a KiCad project and checks the result.
//!
//! Nothing may get lost quietly. What has no place here goes into the [`Report`], in words that
//! people who know the other program understand.

pub mod apart;
pub mod board;
mod builder;
mod compound;
mod copper;
mod edge;
mod finish;
mod frame;
mod group;
mod grown;
mod join;
pub mod labels;
pub mod letters;
mod library;
pub mod lines;
pub mod models;
mod motion;
pub mod outline;
mod page;
mod pictures;
mod present;
mod rank;
mod report;
pub mod rules;
pub mod schematic;
mod symbols;
mod tidy;
mod write;

pub use board::Board;
pub use builder::{Builder, Placed, Port};
pub use compound::Compound;
pub use copper::{growth, lone, polygon_pad, stack, touch};
pub use ecad_sexpr::id_from;
pub use edge::EdgeRepair;
pub use finish::NO_COPPER;
pub use frame::{FrameLook, frame};
pub use group::Member;
pub use grown::{Counts, dimension_format};
pub use join::{Circuit, Joined, Place, join};
pub use library::Library;
pub use models::Models;
pub use motion::{Sides, bounds as geometry_bounds, map_chain, map_geometry, same_geometry};
pub use page::PageNames;
pub use pictures::picture;
pub use report::{Level, Note, Report};
pub use rules::{NetClass, Rule, Rules, Severity, is_pair};
pub use schematic::Schematic;
pub use symbols::Symbols;
pub use write::{Text as Writer, Written, file_name, symbol_doc};

/// A design as it was read, before it is written anywhere.
#[derive(Clone, Debug, Default)]
pub struct Import {
    /// Becomes the name of the project and of its files.
    pub name: String,
    /// The program it comes from, such as "Altium Designer".
    pub source: String,
    pub schematic: Option<Schematic>,
    pub board: Option<Board>,
    /// The footprints of a schematic that came without its board. This board is only there for
    /// them and its layers.
    pub footprints: Option<Board>,
    pub rules: Rules,
    /// 3D models: file name and content.
    pub models: Vec<(String, Vec<u8>)>,
    /// Texts can say `${NAME}` for these.
    pub variables: Vec<(String, String)>,
    /// Checks of boards, by KiCad's names, that are to be more or less strict than usual.
    pub severities: Vec<(String, Severity)>,
    /// The same for schematics.
    pub schematic_severities: Vec<(String, Severity)>,
    pub report: Report,
    /// Other designs that were in the same file.
    pub more: Vec<Import>,
}
