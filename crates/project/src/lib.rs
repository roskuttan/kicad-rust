//! What schematics and boards of a project share: its settings, text variables and formulas.

pub mod bus;
mod classes;
mod embedded;
mod formula;
mod frame;
mod now;
mod numbers;
mod old;
mod picture;
mod project;
mod variables;
mod variants;

pub use classes::{NetClass, NetClasses, Pattern};
pub use embedded::{embed_model, embedded_file, embedded_file_in, embedded_model};
pub use formula::evaluate;
pub use frame::{Anchor, Frame, FrameItem, FrameKind, FrameText, Paper};
pub use numbers::{NumberOrder, NumberRange, NumberRules};
pub use old::from_old_project;
pub use picture::{Image, Picture, Pictures};
pub use project::{
    BusAlias, DrawingRules, MaskRules, Project, SheetRefs, TopSheet, change_file, new_beside,
    settings_beside,
};
pub use variables::{expand, has_variable};
pub use variants::{Setting, Variant, Vary};
