//! What to put on a board, for each of its variants.

use crate::{File, Job, PlaceOptions, parts_list, place};
use ecad_geom::Pt;

/// The files for putting parts on one variant of a board.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Assembly {
    /// Empty for the board as such.
    pub variant: String,
    pub places: File,
    pub parts: File,
}

/// The positions and parts of the board as such, and of each of its variants. If a variant is
/// chosen for the board, only those of that one. Parts that are not fitted are in neither.
pub fn assembly(job: &Job, origin: Pt) -> Vec<Assembly> {
    let options = PlaceOptions { origin, csv: true, skip_dnp: true, ..PlaceOptions::default() };
    let one = |job: &Job| Assembly {
        variant: job.board.variant().to_owned(),
        places: place(job, &options),
        parts: parts_list(job),
    };
    let named = |variant: &str| format!("{}-{}", job.name, in_file_name(variant));
    if !job.board.variant().is_empty() {
        return vec![one(&Job { name: &named(job.board.variant()), ..*job })];
    }
    let mut all = vec![one(job)];
    let variants = job.board.variants();
    if variants.is_empty() {
        return all;
    }
    let mut board = job.board.clone();
    for v in variants {
        if board.choose_variant(&v.name) {
            all.push(one(&Job { board: &board, name: &named(&v.name), stamp: job.stamp }));
        }
    }
    all
}

/// A name without what some systems do not allow in names of files.
fn in_file_name(name: &str) -> String {
    let is_bad = |c: char| c.is_control() || r#"/\:*?"<>|"#.contains(c);
    name.chars().map(|c| if is_bad(c) { '_' } else { c }).collect()
}
