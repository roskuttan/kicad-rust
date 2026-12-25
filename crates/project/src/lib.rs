//! What schematics and boards of a project share: its settings, text variables and formulas.

mod formula;
mod project;
mod variables;

pub use formula::evaluate;
pub use project::{BusAlias, MaskRules, Project, TopSheet};
pub use variables::{expand, has_variable};
