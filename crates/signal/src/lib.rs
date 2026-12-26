//! Calculations about copper on a board: impedance, delay, crosstalk, current and voltage drop.
//! It knows nothing about nets or what they are for.
//!
//! ```no_run
//! use ecad_board::{Board, Layer};
//! use ecad_signal::{Lines, Place, Stack};
//!
//! let board = Board::open("board.kicad_pcb".as_ref()).unwrap();
//! let lines = Lines::new(Stack::of(&board));
//! // A track on the front, with a plane on the back and ground 0.3 mm away on both sides.
//! let place = Place { layer: Layer::F_CU, front: None, back: Some(Layer::B_CU), beside: Some(300_000) };
//! if let Some(line) = lines.single(&place, 250_000) {
//!     println!("{:.0} ohms, {:.1} ps/mm", line.ohms, line.delay);
//! }
//! let width = lines.pair_width_for(&place, 90.0, 150_000, 100_000..=2_000_000);
//! ```

pub mod current;
pub mod field;
pub mod hole;
pub mod loss;
mod lines;
mod stack;

pub use lines::{Coupling, FASTEST, Lines, Pair, Single};
pub use stack::{Copper, Insulation, Known, Place, Stack};
