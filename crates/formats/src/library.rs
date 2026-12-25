//! Libraries of other programs.

use ecad_import::Report;
use ecad_sexpr::Doc;

/// The parts of a library, as files of ours.
#[derive(Clone, Debug, Default)]
pub struct Library {
    /// The program it comes from.
    pub source: String,
    /// Each symbol by its name, in a library of its own. Its field names the footprint without a
    /// library.
    pub symbols: Vec<(String, Doc)>,
    /// Footprints by their names. They name their 3D models without a folder.
    pub footprints: Vec<(String, Doc)>,
    /// The files of the 3D models.
    pub models: Vec<(String, Vec<u8>)>,
    /// What the user has to know.
    pub report: Report,
}

/// Reads a library of another program. `None` if it is not one that we know, so also for those of
/// KiCad. The name of the file is only for programs whose files do not say what they are. A design
/// of EasyEDA is a library too, because people can only save all their parts as one.
pub fn read_library(name: &str, bytes: &[u8]) -> Option<Library> {
    let library = ecad_eagle::import_library(bytes)
        .or_else(|| ecad_easyeda::import_library(bytes))
        .or_else(|| ecad_cadence::import_library(name, bytes))
        .or_else(|| ecad_altium::import_library(bytes))?;
    Some(Library {
        symbols: library.symbol_docs(),
        footprints: library.footprint_docs(),
        source: library.source,
        models: library.models.into_files(),
        report: library.report,
    })
}

/// Whether a zip is one file of another program, whose parts only make sense together.
pub fn is_archive(bytes: &[u8]) -> bool {
    ecad_easyeda::is_archive(bytes)
}
