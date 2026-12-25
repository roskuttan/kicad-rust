//! Scripts for boards and schematics, in [PartScript](https://github.com/roskuttan/PartScript).
//!
//! [`run`] runs a script on a board and [`run_on_sheets`] on a schematic. Everything goes through
//! [`Board::edit`] and [`Design::edit_all`], as in the window: a script is one step to undo, and one
//! with a mistake changes nothing. The answer is written for whoever wrote the script, a person or
//! a language model. [`GUIDE`] and [`SHEET_GUIDE`] teach the words.

mod board;
mod flat;
mod schematic;
mod values;

pub use board::origin;
pub use schematic::STEP;

use board::BoardWorld;
use ecad_board::{Board, EditError};
use ecad_geom::Pt;
use ecad_schematic::Design;
use ecad_sexpr::NodeId;
use flat::NoSolids;
use kern_script::{Options, Runner, check_in};
use schematic::SheetWorld;
use std::time::Duration;

/// How to write scripts, short enough to give to a language model each time.
pub const GUIDE: &str = include_str!("../GUIDE.md");
/// The same for scripts on schematics.
pub const SHEET_GUIDE: &str = include_str!("../SHEET_GUIDE.md");

/// What came of a script.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Answer {
    /// What it printed, or its mistakes with their lines and how to fix them.
    pub text: String,
    /// Without mistakes.
    pub ok: bool,
    /// Whether the board or the schematic changed.
    pub changed: bool,
}

/// How long a script may take.
const LIMIT: Duration = Duration::from_secs(60);

/// Runs a script on a board. `selected` are the items that it finds as `selected`.
pub fn run(board: &mut Board, script: &str, selected: &[NodeId]) -> Answer {
    let options = options();
    let mut answer = Answer { text: String::new(), ok: false, changed: false };
    let done = board.edit(label(script), |edit| {
        let mut world = BoardWorld::new(edit, selected);
        let report = Runner::new(NoSolids).run_in(&mut world, script, &options);
        answer.text = report.to_string();
        answer.ok = report.ok();
        answer.changed = answer.ok && world.changed;
        if answer.ok && world.fills_are_old() {
            answer.text += "note: the zones are still filled as before this script\n";
        }
        if answer.ok { Ok(()) } else { Err(EditError::Stopped) }
    });
    debug_assert_eq!(done.is_ok(), answer.ok);
    answer
}

/// Runs a script on a schematic. New things go on the sheet with this place in
/// [`Design::sheets`], unless the script says otherwise. `selected` are items on it.
pub fn run_on_sheets(design: &mut Design, script: &str, sheet: usize, selected: &[NodeId]) -> Answer {
    let options = options();
    let mut answer = Answer { text: String::new(), ok: false, changed: false };
    let done = design.edit_all(label(script), |edit| {
        let mut world = SheetWorld::new(edit, sheet, selected);
        let report = Runner::new(NoSolids).run_in(&mut world, script, &options);
        answer.text = report.to_string();
        if !report.ok() {
            return Err(EditError::Stopped);
        }
        world.finish()?;
        answer.changed = world.changed;
        Ok(())
    });
    match done {
        Ok(()) => answer.ok = true,
        Err(EditError::Stopped) => {}
        Err(e) => answer.text = format!("the wires could not be made neat: {e}\n"),
    }
    answer
}

fn options() -> Options {
    let mut options = Options::default();
    options.limits.time = Some(LIMIT);
    options
}

/// The place in [`Design::sheets`] of the sheet that scripts would call this, or what to use
/// instead.
pub fn sheet_named(design: &Design, name: &str) -> Result<usize, String> {
    schematic::named_sheet(design, name).map_err(|(what, fix)| format!("{what}\n  fix: {fix}"))
}

/// Where a point of a script, in steps of the grid, is in the file.
pub fn place_on_sheet(design: &Design, sheet: usize, at: [f64; 2]) -> Result<Pt, String> {
    schematic::place(design, sheet, at).map_err(|(what, fix)| format!("{what}\n  fix: {fix}"))
}

/// Finds mistakes without a board: spelling, arguments, results that nothing uses. Gives what
/// [`run`] would say about them, and nothing if there are none.
pub fn check(script: &str) -> String {
    let mistakes = check_in(script, &board::WORDS);
    mistakes.iter().map(|d| format!("{d}\n")).collect()
}

/// The same for scripts on schematics.
pub fn check_on_sheets(script: &str) -> String {
    let mistakes = check_in(script, &schematic::WORDS);
    mistakes.iter().map(|d| format!("{d}\n")).collect()
}

/// The words that boards add to the language, methods with a leading dot.
pub fn words() -> Vec<String> {
    board::WORDS.added()
}

/// The words that schematics add.
pub fn sheet_words() -> Vec<String> {
    schematic::WORDS.added()
}

/// What to call the step to undo: the comment at the top of the script, if there is one.
fn label(script: &str) -> String {
    let first = script.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let comment = first.strip_prefix('#').map(|c| c.trim_start_matches('#').trim()).unwrap_or("");
    if comment.is_empty() { "Script".to_owned() } else { comment.chars().take(60).collect() }
}
