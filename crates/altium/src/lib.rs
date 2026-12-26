//! Reads designs of Altium Designer and of the programs made from it: CircuitMaker,
//! CircuitStudio and SOLIDWORKS PCB.

mod convert;
mod document;
mod layers;
mod library;
mod linked;
mod listing;
mod names;
mod project;
mod props;
mod reader;
pub mod records;
mod rules;
mod scope;
mod shapes;
mod sheet;

pub use convert::{Called, Converted, PartLink, convert, design_rules};
pub use document::{Dialect, Document};
pub use ecad_import::Compound;
pub use library::import_library;
pub use project::{Files, Kind, import_board, import_project, import_sheet, look, project_files};
