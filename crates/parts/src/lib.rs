//! Adds parts from files that people download: a zip as part sites and makers give it, or single
//! files. Symbol, footprint and 3D model are joined and kept in the user's own library.
//!
//! ```no_run
//! use ecad_parts::{Found, Same, Store};
//! let mut found = Found::default();
//! found.open("Downloads/TPS54331.zip".as_ref());
//! let store = Store::of_user().ok_or("no place for own parts")?;
//! for added in store.add(&found, Same::KeepBoth)? {
//!     println!("{}", added.name);
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod found;
mod keep;
mod old;
mod share;
pub mod sheet;
mod store;

pub use found::{Found, LeftOut, Part};
pub use keep::{Kept, keep};
pub use share::Shared;
pub use store::{Added, Same, Store};
