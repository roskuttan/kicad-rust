//! Whether all parts fit on a board that somebody drew, and if not, what would help.

use crate::problem::Problem;
use crate::{Options, arrange};
use ecad_board::Board;
use ecad_roles::Roles;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Fit {
    /// What the parts take on the fuller side with what they need around them, in square millimetres.
    pub needed: f64,
    /// What the board has on one side, without the areas where no parts may be.
    pub there: f64,
    /// How many times as long and wide the board has to be until everything has a place. 1 if it has.
    /// `None` if that would not help either.
    pub larger: Option<f64>,
    /// Whether everything fits as it is if parts may go to both sides.
    pub both_sides: bool,
}

/// How exact the answer is.
const STEP: f64 = 1.05;
const MOST: f64 = 4.0;
/// A place for all is found or not long before the best one is.
const EFFORT: f64 = 0.3;

/// Looks for the size at which all parts find a place on a board, in the shape that it has. This takes a
/// few searches. `None` if `goes_on` ended it, or if nobody drew an edge.
pub fn fit(board: &Board, roles: &Roles, options: &Options, goes_on: crate::Progress) -> Option<Fit> {
    let problem = Problem::new(board, roles.clone(), options);
    if problem.has_no_outline {
        return None;
    }
    let (needed, there) = (crate::frame::needed(&problem.parts), problem.region.free_area(0).max(problem.region.free_area(1)));
    let fits = |grown: f64, both_sides: bool| -> Option<bool> {
        let options = Options { grown, both_sides, count: 1, effort: options.effort * EFFORT, ..options.clone() };
        let found = arrange(board, roles.clone(), &options, &|_| goes_on(0.0));
        // Nothing may move if all parts are fixed.
        found.first().map(|f| f.no_room.is_empty())
    };
    if fits(1.0, options.both_sides)? {
        return Some(Fit { needed, there, larger: Some(1.0), both_sides: true });
    }
    let both_sides = !options.both_sides && fits(1.0, true)?;
    let mut larger = None;
    let mut grown = (needed / there.max(1.0)).sqrt().max(1.0) * STEP;
    while grown < MOST {
        if fits(grown, options.both_sides)? {
            larger = Some(grown);
            break;
        }
        grown *= STEP;
    }
    Some(Fit { needed, there, larger, both_sides })
}

impl Fit {
    pub fn is_good(&self) -> bool {
        self.larger == Some(1.0)
    }

    /// What to tell a person if it does not fit, in one or two sentences.
    pub fn text(&self) -> String {
        let cm = |mm: f64| format!("{:.1} cm²", mm / 100.0);
        let what = if self.needed > self.there {
            format!("The parts take {} and the board has {}, so they cannot all fit", cm(self.needed), cm(self.there))
        } else {
            let share = 100.0 * self.needed / self.there.max(1.0);
            format!("The parts take {share:.0} % of the board, but not all find a place with their shapes")
        };
        let larger = self.larger.map(|l| format!("a board {:.0} % longer and wider", 100.0 * (l - 1.0)));
        let both = self.both_sides.then(|| "parts on both sides".to_owned());
        let help: Vec<String> = larger.into_iter().chain(both).collect();
        match help.is_empty() {
            true => format!("{what}. Larger boards of the same shape do not help either"),
            false => format!("{what}. What helps: {}", help.join(", or ")),
        }
    }
}
