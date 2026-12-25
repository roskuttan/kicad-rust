//! Scripts for boards, in [PartScript](https://github.com/roskuttan/PartScript).
//!
//! [`run`] runs a script on a board. Everything goes through [`Board::edit`], as in the window: a
//! script is one step to undo, and one with a mistake changes nothing. The answer is written for
//! whoever wrote the script, a person or a language model. [`GUIDE`] teaches the words.

mod board;
mod flat;
mod values;

pub use board::origin;

use board::BoardWorld;
use ecad_board::{Board, EditError};
use ecad_sexpr::NodeId;
use flat::NoSolids;
use kern_script::{Options, Runner, check_in};
use std::time::Duration;

/// How to write scripts, short enough to give to a language model each time.
pub const GUIDE: &str = include_str!("../GUIDE.md");

/// What came of a script.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Answer {
    /// What it printed, or its mistakes with their lines and how to fix them.
    pub text: String,
    /// Without mistakes.
    pub ok: bool,
    /// Whether the board changed.
    pub changed: bool,
}

/// How long a script may take.
const LIMIT: Duration = Duration::from_secs(60);

/// Runs a script on a board. `selected` are the items that it finds as `selected`.
pub fn run(board: &mut Board, script: &str, selected: &[NodeId]) -> Answer {
    let mut options = Options::default();
    options.limits.time = Some(LIMIT);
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

/// Finds mistakes without a board: spelling, arguments, results that nothing uses. Gives what
/// [`run`] would say about them, and nothing if there are none.
pub fn check(script: &str) -> String {
    let mistakes = check_in(script, &board::WORDS);
    mistakes.iter().map(|d| format!("{d}\n")).collect()
}

/// The words that boards add to the language, methods with a leading dot.
pub fn words() -> Vec<String> {
    board::WORDS.added()
}

/// What to call the step to undo: the comment at the top of the script, if there is one.
fn label(script: &str) -> String {
    let first = script.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let comment = first.strip_prefix('#').map(|c| c.trim_start_matches('#').trim()).unwrap_or("");
    if comment.is_empty() { "Script".to_owned() } else { comment.chars().take(60).collect() }
}
