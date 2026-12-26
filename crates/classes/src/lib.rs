//! Sorts the fast signals of a board into net classes, works out how wide their tracks have to be
//! on each layer, and which of them have to be equally long.
//!
//! [`plan`] needs no settings: the parts and nets say what a signal is, the layer stack says how
//! wide its track has to be. [`Plan::store`] writes it the way KiCad keeps such things: net classes
//! with a tuning profile for each impedance, and custom rules for lengths and layers. So it is all
//! there in KiCad too, and people can change it.

mod group;
mod lines;
mod write;

pub use group::Group;
pub use lines::{Class, Line, Smallest};

use ecad_advice::Advisor;
use ecad_board::{Beside, Board, NetId};
use ecad_rules::Rules;
use ecad_shape::Places;
use std::io;
use std::path::Path;

/// What the fast signals of a board should get.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    /// One for each impedance and bus.
    pub classes: Vec<Class>,
    /// Lines that have to be equally long.
    pub groups: Vec<Group>,
    /// Fast nets that are in a class which somebody chose. They stay as they are.
    pub kept: Vec<NetId>,
    /// The smallest track and gap in the settings of the board are larger than what is needed, but
    /// makers of boards can do these.
    pub smallest: Option<Smallest>,
    /// Of signals through vias, in picoseconds for each millimetre.
    via_delay: f64,
    names: Vec<String>,
}

/// Which signals a plan is about.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Scope {
    /// Those that nobody chose a net class for.
    #[default]
    Open,
    /// All, as if nobody had set up anything.
    All,
}

/// Works out the classes for the fast signals of a board. Its layer stack has to be decided, its
/// parts may still be anywhere.
pub fn plan(board: &Board, scope: Scope) -> Plan {
    let rules = Rules::load(board, &Places::new(board));
    let advisor = Advisor::new(board, &rules);
    plan_with(board, &rules, &advisor, scope)
}

/// The same for a board that is known already.
pub fn plan_with(board: &Board, rules: &Rules, advisor: &Advisor, scope: Scope) -> Plan {
    let is_free = |net: NetId| {
        let class = rules.net_class(net);
        scope == Scope::All || class.parts.iter().all(|p| &**p == ecad_rules::DEFAULT || write::is_ours(p))
    };
    let (classes, kept, smallest) = lines::classes(board, rules, advisor, &is_free);
    let groups = group::groups(&advisor.intent, &advisor.roles, &is_free);
    let insulation = advisor.lines.stack.between.iter().flat_map(|b| &b.sheets);
    let (height, slow) = insulation.fold((0.0, 0.0), |(h, s), sheet| {
        (h + sheet.height, s + sheet.height * sheet.permittivity.sqrt())
    });
    let via_delay = if height > 0.0 { ecad_signal::FASTEST * slow / height } else { 0.0 };
    Plan { classes, groups, kept, smallest, via_delay, names: board.nets.clone() }
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.classes.is_empty() && self.groups.is_empty()
    }

    /// Writes it to the project and the rules next to a board. What other people wrote there stays,
    /// and what an earlier plan wrote goes.
    pub fn store(&self, board: &Path) -> io::Result<()> {
        ecad_project::change_file(board, |json| self.change_settings(json))?;
        let file = board.with_extension("kicad_dru");
        let old = match std::fs::read_to_string(&file) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        match self.change_rules(old.as_deref()) {
            Some(new) if Some(&new) != old.as_ref() => std::fs::write(file, new),
            _ => Ok(()),
        }
    }

    /// Lets a board go by the plan without writing any file. Set [`Board::beside`] back once it is
    /// stored or dropped.
    pub fn try_on(&self, board: &mut Board) {
        let mut json = match &board.beside.settings {
            Some(text) => serde_json::from_str(text).ok(),
            None if board.path.as_os_str().is_empty() => None,
            None => ecad_project::settings_beside(&board.path),
        }
        .unwrap_or_else(|| serde_json::json!({}));
        self.change_settings(&mut json);
        let old = board.beside.rules.as_deref().map(str::to_owned).or_else(|| {
            let is_file = !board.path.as_os_str().is_empty();
            is_file.then(|| std::fs::read_to_string(board.path.with_extension("kicad_dru")).ok())?
        });
        let rules = self.change_rules(old.as_deref()).or(old).map(Into::into);
        board.beside = Beside { settings: Some(json.to_string().into()), rules };
    }
}
