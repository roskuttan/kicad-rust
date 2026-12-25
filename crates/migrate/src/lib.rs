//! Brings over what someone made with another program, all at once: looks through a folder, or a
//! zip, for designs and libraries of parts, and turns each of them into one of ours.
//!
//! ```no_run
//! use ecad_migrate::{Plan, place_for};
//! use ecad_parts::Store;
//! let source = "Altium".as_ref();
//! let plan = Plan::look(source, &|_| true)?;
//! let store = Store::of_user();
//! let done = plan.run(&place_for(source, None), store.as_ref(), &|_| true)?;
//! print!("{done}");
//! # Ok::<(), std::io::Error>(())
//! ```

mod libraries;
mod look;
mod run;
mod unpack;

pub use look::{Design, Found, Plan};
pub use run::{Done, LibraryDone, Progress, place_for};
pub use unpack::is_packed;
