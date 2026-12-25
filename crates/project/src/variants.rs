//! What can differ between the variants of a design, in its schematic and on its board.

/// A version of a design that has the same board but not the same parts on it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Variant {
    pub name: String,
    pub description: String,
}

/// One of the yes-or-no settings that a variant can change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    /// The part is on the finished board.
    Fitted,
    InPartsList,
    OnBoard,
    InSimulation,
    InPositionFiles,
}

impl Setting {
    pub const ALL: [Setting; 5] = [
        Setting::Fitted,
        Setting::InPartsList,
        Setting::OnBoard,
        Setting::InSimulation,
        Setting::InPositionFiles,
    ];
}

/// What to change about a part in a variant. `None` makes it the same as without a variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Vary<'a> {
    Setting(Setting, Option<bool>),
    Field(&'a str, Option<&'a str>),
    /// Nothing is different any more.
    Same,
}
