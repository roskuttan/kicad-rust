//! Design rules: net classes, board setup and custom rules, evaluated as KiCad does.
//!
//! [`Rules::load`] reads what applies to a board, and a [`Checker`] tells what it means for actual
//! items:
//!
//! ```no_run
//! # use ecad_rules::{Item, Kind, NoShapes, Rules};
//! # let board = ecad_board::Board::open("board.kicad_pcb".as_ref()).unwrap();
//! let rules = Rules::load(&board, &NoShapes);
//! let check = rules.on(&board, &NoShapes);
//! let (track, via) = (Item::Track(&board.tracks[0]), Item::Via(&board.vias[0]));
//! let clearance = check.eval(Kind::Clearance, track, Some(via), Some(board.tracks[0].layer));
//! println!("{:?}", clearance.map(|c| (c.min(), c.title())));
//! ```

mod bus;
mod context;
mod dru;
mod engine;
mod expr;
mod function;
mod implicit;
mod item;
mod kind;
mod known;
mod local;
mod netclass;
mod pattern;
mod property;
mod quantity;
mod rule;
mod settings;
mod shapes;
mod sort;
mod teardrops;
mod value;

pub use context::side;
pub use dru::RuleError;
pub use engine::{Checker, Rules};
pub use expr::{Expr, ExprError, Units};
pub use function::Function;
pub use item::Item;
pub use kind::Kind;
pub use known::pair_name;
pub use local::ZoneConnection;
pub use netclass::{DEFAULT, NetClass, NetClasses, Size};
pub use pattern::matches_ignoring_case;
pub use property::Property;
pub use rule::{Constraint, Disallow, Limit, Options, Range, Rule, Source};
pub use settings::{ClassAssignment, Settings, Setup, Severity, TuningLayer, TuningProfile};
pub use shapes::{NoShapes, Part, Shapes};
pub use teardrops::{TeardropStyle, Teardrops};
pub use value::PropertyValue;
