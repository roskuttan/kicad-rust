//! Brings a board up to date with its schematic: new parts, changed values and nets. Port of
//! KiCad's `BOARD_NETLIST_UPDATER`, except that new parts are laid out side by side below the
//! board instead of on one pile.
//!
//! ```no_run
//! use ecad_library::Libraries;
//! use ecad_schematic::{Audience, Design, Nets};
//! let design = Design::load("a.kicad_sch".as_ref())?;
//! let mut board = ecad_board::Board::open("a.kicad_pcb".as_ref())?;
//! let components = design.components(&Nets::new(&design), Audience::Board);
//! let variants = design.variants();
//! let libraries = Libraries::for_project(".".as_ref());
//! let options = ecad_update::Options::default();
//! let plan = ecad_update::preview(&mut board, &components, &variants, &libraries, &options)?;
//! plan.changes.iter().for_each(|c| println!("{c}"));
//! ecad_update::apply(&mut board, &components, &variants, &libraries, &options)?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod arrange;
mod follow;
mod links;
mod parts;
mod report;
mod run;
mod variants;

pub use arrange::wait;
pub use links::{Link, links};
pub use parts::filters;
pub use report::{Change, Note, NoteKind, Report, What};

use ecad_board::{Board, EditError};
use ecad_library::Libraries;
use ecad_schematic::{Component, Variant};

/// What an update may do. The defaults are those of KiCad.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Options {
    /// Finds the footprint of a component by its reference, not by the link to its symbol.
    pub by_reference: bool,
    /// Changes footprints for which the schematic names another one.
    pub replace_footprints: bool,
    /// Removes footprints that are not in the schematic.
    pub delete_extra: bool,
    /// Also changes and removes locked footprints.
    pub override_locks: bool,
    /// Brings over fields and attributes such as "do not populate".
    pub update_fields: bool,
    /// Removes fields that the symbol does not have.
    pub remove_extra_fields: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            by_reference: false,
            replace_footprints: true,
            delete_extra: false,
            override_locks: false,
            update_fields: true,
            remove_extra_fields: false,
        }
    }
}

/// Changes the board, as one step that can be undone. `variants` are those of the design.
pub fn apply(
    board: &mut Board,
    components: &[Component],
    variants: &[Variant],
    libraries: &Libraries,
    options: &Options,
) -> Result<Report, EditError> {
    let old = follow::Joined::new(board);
    board.edit("Update from schematic", |e| {
        run::run(e, &old, components, variants, libraries, options)
    })
}

/// Finds out what [`apply`] would do. The board stays as it is.
pub fn preview(
    board: &mut Board,
    components: &[Component],
    variants: &[Variant],
    libraries: &Libraries,
    options: &Options,
) -> Result<Report, EditError> {
    let old = follow::Joined::new(board);
    let mut report =
        board.try_out(|e| run::run(e, &old, components, variants, libraries, options))?;
    // The new footprints are gone again.
    report.added.clear();
    for c in &mut report.changes {
        if matches!(c.what, What::Added { .. }) {
            c.node = None;
        }
    }
    Ok(report)
}
