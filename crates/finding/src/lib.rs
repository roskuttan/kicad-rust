//! What checks find: electrical rule checks of schematics and design rule checks of boards say it
//! in the same way, so that one list can show both.

use ecad_geom::{Nm, Pt};
use ecad_sexpr::NodeId;

/// How bad a finding is. Worse ones are greater.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Ignore,
    Warning,
    Error,
}

impl Severity {
    /// The name in project files.
    pub fn parse(name: &str) -> Option<Severity> {
        Some(match name {
            "ignore" => Severity::Ignore,
            "warning" => Severity::Warning,
            "error" => Severity::Error,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Severity::Ignore => "ignore",
            Severity::Warning => "warning",
            Severity::Error => "error",
        }
    }
}

/// `K` lists the kinds of findings that a check can have.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding<K> {
    pub kind: K,
    pub severity: Severity,
    /// A sentence for people, with the names and numbers.
    pub message: String,
    pub at: Pt,
    /// The sheet of a schematic, by its place in the design. Boards have none.
    pub sheet: Option<usize>,
    /// The layer of a board, by its name in files.
    pub layer: Option<String>,
    /// The things that it is about, the most important first. Up to four.
    pub items: Vec<Involved>,
    /// The rule that is broken, if it has a name.
    pub rule: Option<String>,
    pub wanted: Option<Nm>,
    pub actual: Option<Nm>,
    /// The way that is `actual` long, if that is not simply the gap between the items.
    pub path: Vec<Pt>,
    /// More sentences, one for each thing that is wrong.
    pub details: Vec<String>,
    /// Someone looked at it and decided that it is fine. Holds what they wrote about it.
    pub excluded: Option<String>,
}

/// Something that a finding is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Involved {
    pub node: NodeId,
    /// Empty if the file gives it none.
    pub uuid: String,
    pub sheet: Option<usize>,
    pub at: Pt,
    /// What it is, for people: `Symbol R1 Pin 2 [Passive, Line]`.
    pub name: String,
}

impl<K> Finding<K> {
    pub fn new(kind: K, severity: Severity, message: impl Into<String>, at: Pt) -> Finding<K> {
        Finding {
            kind,
            severity,
            message: message.into(),
            at,
            sheet: None,
            layer: None,
            items: Vec::new(),
            rule: None,
            wanted: None,
            actual: None,
            path: Vec::new(),
            details: Vec::new(),
            excluded: None,
        }
    }
}
