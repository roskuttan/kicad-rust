//! How near to the real ones the chips of a running board are. What isn't simulated is said.

use super::brain::Brain;
use super::build::Plan;
use super::{Doing, analog};
use crate::Grade;
use crate::checked::checked;
use crate::known::{self, ChipKind, Way};
use crate::relay;
use crate::stand::RESISTORS;
use crate::triangle;
use ecad_roles::Kind;

/// How a part does its work on the running board, the best first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Likeness {
    /// Runs its real program, instruction by instruction.
    Program,
    /// Does what its data sheet says, and its figures were compared with it.
    Sheet,
    /// The same, but with typical figures that nobody has compared with the sheet yet.
    Typical,
    /// Does its work in a simpler way than the real one, or with usual figures.
    Near,
    /// Takes its current at most. What it would do is missing.
    Not,
}

/// The sheet of figures that somebody wrote into the part.
const BY_HAND: &str = "the figures in its own field";

/// How a part does its work.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Mark {
    pub part: u32,
    pub like: Likeness,
    /// What is like the real one, and what isn't.
    pub says: String,
    /// The data sheet that its figures were compared with, if they were.
    pub sheet: Option<String>,
}

/// The marks of all parts that do more than resist and keep, but for processors.
pub(super) fn marks(plan: &Plan) -> Vec<Mark> {
    let view = &plan.view;
    let present = (0..plan.bench.parts.len() as u32).filter(|p| !view.is_absent(*p));
    let of = |part: u32| {
        let names = view.names(part);
        let kind = view.part_kind(part);
        let stand = &plan.bench.parts[part as usize];
        let is_out = stand.grade == Grade::Out;
        let has_current = plan.bench.elements.iter().any(|e| e.part == part);
        let is_network = RESISTORS.iter().any(|w| view.about(part).contains(w));
        let chip = view.known(part).map(|k| k.kind);
        let (like, says) = match kind {
            _ if plan.brains.iter().any(|b| b.part == part) => return None,
            _ if let Some(m) = plan.motors.iter().find(|m| m.part == part) => {
                (Likeness::Near, m.says.clone())
            }
            _ if let Some(d) = plan.devices.iter().find(|d| d.part == part) => {
                let like = if d.lacks.is_empty() { Likeness::Sheet } else { Likeness::Near };
                let board = "with resistors of 10 kΩ at its bus, as such small boards have";
                let all = [d.lacks, if d.is_board { board } else { "" }];
                (like, all.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", "))
            }
            _ if plan.works.contains(&part) => match kind {
                Kind::Relay => {
                    let own = relay::of(view, part);
                    let guess = own.filter(|r| !r.is_told).map(|r| {
                        format!(", its name doesn't tell its coil, one for {} V is a guess", r.volts)
                    });
                    let says = "switches at a usual share of its voltage, after 5 ms";
                    (Likeness::Near, format!("{says}{}", guess.unwrap_or_default()))
                }
                _ if let Some(fit) = plan.wired.get(&part) => {
                    let like = if fit.lacks.is_empty() { Likeness::Sheet } else { Likeness::Near };
                    let takes = if has_current && chip.is_none() { "its own current is guessed" } else { "" };
                    let all = [&*fit.lacks, takes].into_iter().filter(|s| !s.is_empty());
                    (like, all.collect::<Vec<_>>().join(", "))
                }
                _ => (Likeness::Sheet, String::new()),
            },
            _ if has_current && known::shunt(&names).is_some() => (Likeness::Sheet, stand.says.clone()),
            _ if is_out && !kind.is_mechanical() => (Likeness::Not, stand.says.clone()),
            Kind::Regulator => match view.regulator(part).map(|r| r.way) {
                Some(Way::Linear | Way::Adjust) if stand.grade == Grade::Known => {
                    (Likeness::Sheet, stand.says.clone())
                }
                Some(Way::Switching | Way::Mirror) => {
                    let says = format!("{}, evenly and not in pulses", stand.says);
                    (Likeness::Near, says.trim_start_matches(", ").to_owned())
                }
                _ => (Likeness::Near, stand.says.clone()),
            },
            Kind::Transistor => (Likeness::Near, stand.says.clone()),
            Kind::Chip if is_network => return None,
            Kind::Chip | Kind::Connector if has_current => match chip {
                Some(ChipKind::Amplifiers(_)) if analog::is_known(&names) => {
                    (Likeness::Sheet, "speed and limits as usual for its type".to_owned())
                }
                Some(ChipKind::Amplifiers(_)) => {
                    (Likeness::Near, "speed and limits are guessed".to_owned())
                }
                Some(ChipKind::Comparators(_)) => match triangle::delay(&names) {
                    Some(_) => (Likeness::Sheet, String::new()),
                    None => (Likeness::Near, "with a usual delay".to_owned()),
                },
                _ if kind == Kind::Connector && chip != Some(ChipKind::Program) => return None,
                Some(ChipKind::Protector) => (Likeness::Near, stand.says.clone()),
                Some(ChipKind::Program) => {
                    (Likeness::Not, "its kind of processor can't be run yet".to_owned())
                }
                _ => (Likeness::Not, "only takes its current".to_owned()),
            },
            Kind::Chip => (Likeness::Not, "nothing is known of it".to_owned()),
            _ => return None,
        };
        let untold = if view.regulator(part).is_some() { view.untold(part) } else { Vec::new() };
        let says = match (&untold[..], says.is_empty()) {
            ([], _) => says,
            (all, is_empty) => {
                let start = if is_empty { String::new() } else { format!("{says}; ") };
                format!("{start}its sheet doesn't say {}, so usual values stand in", all.join(", "))
            }
        };
        // Until somebody compares them, figures are only typical ones.
        let told = view.facts(part).map(|f| f.sheet.clone().unwrap_or_else(|| BY_HAND.to_owned()));
        let sheet = told.or_else(|| checked(&names).map(|c| c.sheet.to_owned()));
        let like = if like == Likeness::Sheet && (sheet.is_none() || !untold.is_empty()) { Likeness::Typical } else { like };
        Some(Mark { part, like, says, sheet })
    };
    present.filter_map(of).collect()
}

/// That of a processor whose program can be run.
pub(super) fn mark(brain: &Brain, does: &Doing) -> Mark {
    let misses = brain.misses();
    let (like, says) = match does {
        Doing::Nothing => (Likeness::Not, "waits for its program".to_owned()),
        Doing::Other => {
            (Likeness::Not, "what its maker put in, as BOOT0 is high, isn't known".to_owned())
        }
        Doing::Waits => (Likeness::Not, "waits for a new program, as GPIO9 was low".to_owned()),
        _ if misses.is_empty() => (Likeness::Program, String::new()),
        _ => (Likeness::Near, format!("its program uses what is missing: {}", misses.join(", "))),
    };
    Mark { part: brain.part, like, says, sheet: None }
}
