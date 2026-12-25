//! The files that a factory needs to make a board and to put its parts on.

use ecad_board::Board;
use ecad_fab::{ExcellonOptions, GerberOptions, Job, Stamp};

/// A finished file that is not written yet.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Output {
    pub name: String,
    /// What it is for.
    pub about: &'static str,
    pub bytes: Vec<u8>,
}

/// One archive with all layers and holes, and for each variant the places and the list of parts.
pub fn files(board: &Board, name: &str) -> Vec<Output> {
    // A track that lies on a pad belongs to the net of that pad, whatever it was drawn for.
    let mut board = board.clone();
    ecad_connect::settle_nets(&mut board);
    let board = &board;
    let stamp = &Stamp::now();
    let job = Job { board, name, stamp };
    let (plots, holes) = rayon::join(
        || ecad_fab::gerbers(&job, &GerberOptions::to_make()),
        || ecad_fab::excellon(&job, &ExcellonOptions::default()),
    );
    let archive: Vec<_> = plots.into_iter().chain(holes).collect();
    let mut files = vec![Output {
        name: format!("{name}-gerber.zip"),
        about: "Copper, mask, silkscreen, outline and holes",
        bytes: ecad_fab::zip(&archive, stamp),
    }];
    if let Some(bytes) = ecad_paper::drill_map(board, name) {
        let about = "Where the holes are, and how many of each size";
        files.push(Output { name: format!("{name}-drill-map.pdf"), about, bytes });
    }
    let test = ecad_fab::test_points(&job, Default::default());
    files.push(Output {
        name: test.name,
        about: "Where to touch each net, for the electrical test",
        bytes: test.text.into_bytes(),
    });
    for b in ecad_fab::assembly(&job, Default::default()) {
        let both = [(b.places, "Where the machine puts the parts"), (b.parts, "Parts to buy")];
        for (file, about) in both {
            // Without a row under its head it says nothing.
            if file.text.lines().nth(1).is_some() {
                files.push(Output { name: file.name, about, bytes: file.text.into_bytes() });
            }
        }
    }
    files
}
