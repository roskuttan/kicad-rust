//! Electrical rule checks: finds what is not connected, what must not be connected, and what is
//! named or numbered in a way that is probably not meant. Port of KiCad 11's checks.
//!
//! Not done yet: net chains, simulation models, suffixes of reused sheets, pads that a pin
//! map asks for but the footprint lacks, and libraries of KiCad 5.
//!
//! ```no_run
//! use ecad_erc::{Settings, check};
//! let design = ecad_schematic::Design::load("board.kicad_sch".as_ref())?;
//! for finding in check(&design, &Settings::of(&design), None) {
//!     println!("{}: {}", finding.kind.key(), finding.message);
//! }
//! # Ok::<(), ecad_schematic::LoadError>(())
//! ```

mod connections;
mod describe;
mod exclusion;
mod facts;
mod hierarchy;
mod kind;
mod labels;
mod libraries;
mod parts;
mod pins;
mod report;
mod settings;
mod texts;
mod variants;

pub use ecad_finding::{Finding, Involved, Severity};
pub use kind::Kind;
pub use settings::{Settings, SymbolRules};

use ecad_library::Libraries;
use ecad_schematic::{Design, Wiring};
use facts::Facts;
use report::Report;

/// Runs all checks that the project wants. Without libraries, those that need them are left out.
pub fn check(
    design: &Design,
    settings: &Settings,
    libraries: Option<&Libraries>,
) -> Vec<Finding<Kind>> {
    check_wiring(design, &Wiring::new(design), settings, libraries)
}

/// The same for a design whose connections are known already.
pub fn check_wiring(
    design: &Design,
    wiring: &Wiring,
    settings: &Settings,
    libraries: Option<&Libraries>,
) -> Vec<Finding<Kind>> {
    type Check<'a> = &'a (dyn Fn(&mut Report) + Sync);
    let facts = Facts::new(design, wiring);
    let from_libraries = |r: &mut Report| {
        if let Some(l) = libraries {
            libraries::check(r, l);
            variants::check(r, l);
        }
    };
    let all: [Check; 8] = [
        &connections::check,
        &labels::check,
        &hierarchy::check,
        &pins::check,
        &parts::check,
        &texts::check,
        &from_libraries,
        &connections::check_places,
    ];
    let found = rayon::iter::ParallelIterator::flat_map_iter(
        rayon::iter::IntoParallelIterator::into_par_iter(all),
        |check| {
            let mut report = Report::new(&facts, settings);
            check(&mut report);
            report.found
        },
    );
    report::finish(rayon::iter::ParallelIterator::collect(found), design, settings)
}
