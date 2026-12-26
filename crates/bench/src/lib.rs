//! Puts a whole board on the bench: connects power, lets everything take its current, and tells
//! which voltages, currents, losses and temperatures come out. Nothing has to be set up.
//!
//! Boards rarely say how their parts behave. So every part gets a model from its value, one that is
//! common for its family, or a guess, and [`Bench::parts`] says which. What can't be simulated is
//! named rather than guessed: the program of a processor, for one, so that it is only a load.
//!
//! ```no_run
//! use ecad_bench::{Bench, Settings, Work};
//! use ecad_board::Board;
//! use ecad_intent::Intent;
//! use ecad_roles::Roles;
//! use ecad_rules::{NoShapes, Rules};
//!
//! let board = Board::open("board.kicad_pcb".as_ref())?;
//! let roles = Roles::of(&board);
//! let intent = Intent::of(&board, &roles, &Rules::load(&board, &NoShapes));
//! let bench = Bench::new(&board, &roles, &intent, &Settings::default());
//! for supply in bench.supplies(&bench.run(Work::Normal)?) {
//!     println!("{} {:.2} V {:.3} A", board.nets[supply.net.0 as usize], supply.volts, supply.amps);
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod capacitor;
mod cell;
mod checked;
mod copper;
mod drive;
mod element;
mod feed;
mod figures;
mod guard;
mod heat;
mod input;
mod known;
mod live;
mod module;
mod noise;
mod note;
mod pins;
mod relay;
mod report;
mod stand;
mod state;
mod time;
mod triangle;
mod view;
mod warm;

pub use cell::Fades;
pub use copper::{Copper, Losses, Mostly, Reached, Way};
pub use drive::Switched;
pub use element::{Curve, Does, Element, End};
pub use input::Input;
pub use ecad_mcu::{Firmware, open as open_firmware, read as read_firmware};
pub use live::{
    Doing, Drive, Edge, Feel, Hand, Light, Likeness, Live, Loose, Mark, Processor, Screen, Sort, Told, Touch, Trace, Turning,
    work_of, Joins, Own, Visit, Wifi, Wireless,
    is_program, programs_near, Lack, Program, Python, Script, is_python, program_changed,
};
pub use noise::{ABOVE, Hum, Noise, Quiet, Ripple};
pub use note::{During, Note};
pub use pins::pins;
pub use report::{Fed, Hot, Rail, Report, Runs, all_pins, filled};
pub use state::{State, Supply};
pub use time::{Course, Plugged, Story};

use ecad_board::{Board, NetId};
use ecad_intent::Intent;
use ecad_roles::{Kind, Roles};
use stand::Builder;
use view::{Rails, View};

/// How sure the model of a part is.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Grade {
    /// Follows from its value, or it has nothing to do here.
    Value,
    /// Stands in for the part, with what is common for its family.
    Known,
    /// Stands in for the part, and may be far off.
    Guess,
    /// Left out.
    Out,
}

/// The model of a part.
#[derive(Clone, PartialEq, Debug)]
pub struct Stand {
    pub grade: Grade,
    /// What was assumed, or why it is left out. Empty if there is nothing to say.
    pub says: String,
}

/// The parts and the name of a net want different voltages.
#[derive(Clone, PartialEq, Debug)]
pub struct Conflict {
    pub part: u32,
    pub net: NetId,
    /// What the regulator makes.
    pub made: f64,
    /// What the net is called.
    pub named: f64,
    /// Whether resistors set the voltage, rather than the kind of regulator.
    pub by_resistors: bool,
}

/// What the person knows better.
#[derive(Clone, Debug)]
pub struct Settings {
    /// Voltages of supplies.
    pub volts: Vec<(NetId, f64)>,
    /// Currents that something outside of the board takes from a net.
    pub loads: Vec<(NetId, f64)>,
    /// Currents that parts take altogether.
    pub parts: Vec<(u32, f64)>,
    /// The temperature around the board, in °C.
    pub around: f64,
    /// Wind along the board, in metres a second.
    pub wind: f64,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            volts: Vec::new(),
            loads: Vec::new(),
            parts: Vec::new(),
            around: 25.0,
            wind: 0.0,
        }
    }
}

/// How hard the chips work.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Work {
    Normal,
    /// All at their most at the same time.
    Most,
}

/// A board that is ready to be powered up.
#[derive(Debug)]
pub struct Bench<'a> {
    board: &'a Board,
    roles: &'a Roles,
    intent: &'a Intent,
    around: f64,
    wind: f64,
    pub elements: Vec<Element>,
    /// In the order of [`Roles::parts`].
    pub parts: Vec<Stand>,
    pub inputs: Vec<Input>,
    pub conflicts: Vec<Conflict>,
    /// Regulators that are turned off, and what they would make.
    pub off: Vec<(u32, NetId)>,
    /// Supplies that chips turn on, which are taken as on.
    pub switched: Vec<Switched>,
    rails: Rails,
}

impl<'a> Bench<'a> {
    pub fn new(
        board: &'a Board,
        roles: &'a Roles,
        intent: &'a Intent,
        settings: &Settings,
    ) -> Bench<'a> {
        let view = View { board, roles, intent };
        let plain = Stand { grade: Grade::Value, says: String::new() };
        let parts = vec![plain; roles.parts.len()];
        let mut b = Builder { view, elements: Vec::new(), parts, off: Vec::new() };
        let count = roles.parts.len() as u32;
        // Modules with a processor are plugged into connectors.
        let is_chip = |part: u32| match view.part_kind(part) {
            Kind::Chip => !stand::RESISTORS.iter().any(|w| view.about(part).contains(w)),
            Kind::Connector => is_module(&view, part),
            _ => false,
        };
        for part in 0..count {
            if is_chip(part) && !view.is_absent(part) {
                b.chip(part);
            } else {
                b.plain(part);
            }
        }
        b.join_batteries();
        for &(net, amps) in &settings.loads {
            let does = Does::Load { normal: amps, most: amps, volts: 1.0 };
            b.add(input::NOBODY, does, [End::Net(net), End::Ground]);
        }
        let mut rails = Rails::new(&view, &b.elements, &settings.volts);
        let mut waiting = Vec::new();
        for part in 0..count {
            let is_regulator = view.part_kind(part) == Kind::Regulator;
            if !is_regulator && !is_chip(part) || view.is_absent(part) {
                continue;
            }
            let found = feed::outputs(&view, &rails, part);
            if found.is_empty() && is_regulator {
                match view.regulator(part).map(|k| k.way) {
                    Some(known::Way::Charger) => b.charger(part),
                    Some(known::Way::Lights) => {
                        b.say(part, Grade::Out, "sends a set current through lights")
                    }
                    _ => b.say(part, Grade::Out, "what it makes from what isn't known"),
                }
            }
            waiting.extend(found);
        }
        let mut conflicts = Vec::new();
        let mut inputs = Vec::new();
        for (guess, connects) in [(false, false), (false, true), (true, true)] {
            if connects {
                b.inputs(&mut rails, &mut inputs, false);
            }
            loop {
                let before = waiting.len();
                waiting = b.regulators(&mut rails, waiting, &mut conflicts, guess);
                if waiting.len() == before {
                    break;
                }
            }
        }
        b.inputs(&mut rails, &mut inputs, true);
        let (wanted, _) = input::wanted(&b, &rails);
        let switched = b.turn_on(&mut rails, &wanted);
        for &(part, amps) in &settings.parts {
            set_load(&mut b, part, amps);
        }
        // Loads take less than their current only where the voltage is far too low.
        for e in &mut b.elements {
            if let Does::Load { volts, .. } = &mut e.does {
                let at = |end: End| end.net(&view).and_then(|n| rails.volts(n));
                let above = at(e.ends[0]).unwrap_or(3.3);
                *volts = (above - at(e.ends[1]).unwrap_or(0.0)).abs().max(0.5);
            }
        }
        let Builder { elements, parts, off, .. } = b;
        Bench {
            board,
            roles,
            intent,
            around: settings.around,
            wind: settings.wind,
            elements,
            parts,
            inputs,
            conflicts,
            off,
            switched,
            rails,
        }
    }

    /// Parts that do what their program says, which is not simulated.
    pub fn programs(&self) -> Vec<u32> {
        let view = self.view();
        let is_one = |part: &u32| {
            let known = known::chip(&view.names(*part));
            self.elements.iter().any(|e| e.part == *part)
                && known.is_some_and(|k| k.kind == known::ChipKind::Program)
        };
        (0..self.parts.len() as u32).filter(is_one).collect()
    }

    /// Chips with figures that are usual for their family, which nobody has compared with their data
    /// sheets.
    pub fn typical(&self) -> Vec<u32> {
        let view = self.view();
        let is_one = |part: &u32| {
            self.parts[*part as usize].grade == Grade::Known
                && matches!(view.part_kind(*part), Kind::Chip | Kind::Regulator)
                && checked::checked(&view.names(*part)).is_none()
                && view.facts(*part).is_none()
        };
        (0..self.parts.len() as u32).filter(is_one).collect()
    }

    pub(crate) fn view(&self) -> View<'a> {
        View { board: self.board, roles: self.roles, intent: self.intent }
    }
}

/// Whether a connector holds a module whose current is known, such as a Compute Module.
fn is_module(view: &View, part: u32) -> bool {
    let known = known::chip(&view.names(part));
    known.is_some_and(|k| k.kind == known::ChipKind::Program)
        && view.pads(part).any(|r| view.is_out(r))
}

/// Shares a current among the supply pins of a part, as it was shared before.
fn set_load(b: &mut Builder, part: u32, amps: f64) {
    let own = |e: &&mut Element| e.part == part && matches!(e.does, Does::Load { .. });
    let shares = b.elements.iter_mut().filter(own).filter_map(|e| match &mut e.does {
        Does::Load { normal, most, .. } => Some((normal, most)),
        _ => None,
    });
    let shares: Vec<_> = shares.collect();
    let sum: f64 = shares.iter().map(|s| *s.0).sum();
    let count = shares.len() as f64;
    for (normal, most) in shares {
        *normal = if sum > 0.0 { *normal / sum * amps } else { amps / count };
        *most = *normal;
    }
    b.say(part, Grade::Value, format!("a load of {}, as told", crate::amps(amps)));
}

/// `35 mA`, `1.2 A`.
pub fn amps(amps: f64) -> String {
    match amps.abs() {
        a if a >= 0.9995 => format!("{} A", three(amps)),
        a if a >= 0.9995e-3 => format!("{} mA", three(amps * 1e3)),
        a if a >= 0.9995e-6 => format!("{} µA", three(amps * 1e6)),
        a if a >= 1e-8 => format!("{} nA", three(amps * 1e9)),
        _ => "0 mA".to_owned(),
    }
}

/// Up to three digits that count.
pub fn three(value: f64) -> String {
    let places = match value.abs() {
        v if v >= 99.95 => 0,
        v if v >= 9.995 => 1,
        _ => 2,
    };
    let text = format!("{value:.places$}");
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    }
}

/// The sides of a part between which nothing conducts.
#[derive(Clone, PartialEq, Debug)]
pub struct Sides {
    /// The pads of each side. Those that are joined to neither are in none.
    pub pads: Vec<Vec<ecad_roles::PadRef>>,
    /// Which of them hangs on the mains, if the part is made for that.
    pub mains: Option<usize>,
}

/// The sides of a power module or a relay: its input before its output, its coil before its contacts.
/// `None` for all others, also if they isolate something.
pub fn sides(board: &Board, roles: &Roles, intent: &Intent, part: u32) -> Option<Sides> {
    let view = View { board, roles, intent };
    if let Some(own) = view.module(part) {
        let mains = (own.told.takes == module::Takes::Mains).then_some(0);
        return Some(Sides { pads: view.module_sides(part).to_vec(), mains });
    }
    if view.part_kind(part) != Kind::Relay {
        return None;
    }
    let own = relay::of(&view, part)?;
    let coil = own.coils.iter().flatten().copied().collect();
    let contacts = own.contacts.iter().flatten().flatten().copied().collect();
    Some(Sides { pads: vec![coil, contacts], mains: None })
}
