//! A design rule: what it asks for, and where it applies.

use crate::expr::Expr;
use crate::kind::Kind;
use crate::local::ZoneConnection;
use crate::settings::Severity;
use ecad_board::LayerSet;
use ecad_geom::Nm;
use ecad_sexpr::NodeId;

#[derive(Clone, Debug)]
pub struct Rule {
    pub name: String,
    pub source: Source,
    /// Always applies if there is none.
    pub condition: Option<Expr>,
    /// The condition as written.
    pub condition_text: String,
    /// Applies on all layers if there are none.
    pub layers: Option<LayerSet>,
    pub severity: Severity,
    pub constraints: Vec<Constraint>,
}

/// Where a rule comes from.
#[derive(Clone, PartialEq, Debug)]
pub enum Source {
    /// Written by the user in a `.kicad_dru` file.
    Custom,
    BoardSetup,
    /// Holds the name of the class. It may be a combination of several.
    NetClass(String),
    /// Holds the name of the class that has the profile.
    TuningProfile(String),
    /// A zone that keeps things out.
    Keepout(NodeId),
}

impl Rule {
    pub(crate) fn implicit(name: impl Into<String>, source: Source) -> Rule {
        Rule {
            name: name.into(),
            source,
            condition: None,
            condition_text: String::new(),
            layers: None,
            severity: Severity::Undefined,
            constraints: Vec::new(),
        }
    }

    pub fn is_custom(&self) -> bool {
        self.source == Source::Custom
    }

    /// How reports call it.
    pub fn title(&self) -> String {
        if self.is_custom() { format!("rule '{}'", self.name) } else { self.name.clone() }
    }
}

/// Limits for a value. Distances are in nanometres, times in attoseconds.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Range {
    pub min: Option<Nm>,
    /// The best value.
    pub opt: Option<Nm>,
    pub max: Option<Nm>,
}

#[derive(Clone, Debug)]
pub struct Constraint {
    pub kind: Kind,
    /// Ratios are in thousandths.
    pub range: Range,
    pub disallow: Disallow,
    pub zone_connection: Option<ZoneConnection>,
    pub options: Options,
    /// For [`Kind::ReturnPath`]: the layer that the current returns on, and optionally its net.
    pub return_path: Option<(String, String)>,
    /// For [`Kind::Assertion`]: what must hold.
    pub test: Option<Expr>,
}

impl Constraint {
    pub fn new(kind: Kind) -> Constraint {
        Constraint {
            kind,
            range: Range::default(),
            disallow: Disallow::default(),
            zone_connection: None,
            options: Options::default(),
            return_path: None,
            test: None,
        }
    }

    pub(crate) fn min(kind: Kind, min: Nm) -> Constraint {
        Constraint { range: Range { min: Some(min), ..Range::default() }, ..Constraint::new(kind) }
    }

    pub(crate) fn min_opt(kind: Kind, min: Nm, opt: Nm) -> Constraint {
        let range = Range { min: Some(min), opt: Some(opt), max: None };
        Constraint { range, ..Constraint::new(kind) }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Options {
    /// The skew is between the two nets of each pair instead of between all nets.
    pub within_pairs: bool,
    /// The range is given as a length.
    pub is_length: bool,
    /// The range is given as a time.
    pub is_time: bool,
}

/// Kinds of items that a rule forbids.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Disallow(pub u16);

impl Disallow {
    pub const NONE: Disallow = Disallow(0);
    pub const THROUGH_VIAS: Disallow = Disallow(1);
    pub const MICRO_VIAS: Disallow = Disallow(1 << 1);
    pub const BLIND_VIAS: Disallow = Disallow(1 << 2);
    pub const BURIED_VIAS: Disallow = Disallow(1 << 3);
    pub const VIAS: Disallow = Disallow(0b1111);
    pub const TRACKS: Disallow = Disallow(1 << 4);
    pub const PADS: Disallow = Disallow(1 << 5);
    pub const ZONES: Disallow = Disallow(1 << 6);
    pub const TEXTS: Disallow = Disallow(1 << 7);
    pub const GRAPHICS: Disallow = Disallow(1 << 8);
    pub const HOLES: Disallow = Disallow(1 << 9);
    pub const FOOTPRINTS: Disallow = Disallow(1 << 10);

    pub(crate) fn from_name(name: &str) -> Option<Disallow> {
        Some(match name {
            "track" => Disallow::TRACKS,
            "via" => Disallow::VIAS,
            "through_via" => Disallow::THROUGH_VIAS,
            "blind_via" => Disallow::BLIND_VIAS,
            "buried_via" => Disallow::BURIED_VIAS,
            "micro_via" => Disallow::MICRO_VIAS,
            "pad" => Disallow::PADS,
            "zone" => Disallow::ZONES,
            "text" => Disallow::TEXTS,
            "graphic" => Disallow::GRAPHICS,
            "hole" => Disallow::HOLES,
            "footprint" => Disallow::FOOTPRINTS,
            _ => return None,
        })
    }

    pub fn any(self) -> bool {
        self.0 != 0
    }

    pub fn meets(self, other: Disallow) -> bool {
        self.0 & other.0 != 0
    }
}

impl std::ops::BitOrAssign for Disallow {
    fn bitor_assign(&mut self, other: Disallow) {
        self.0 |= other.0;
    }
}

/// The answer for actual items: what applies to them, and which rule says so.
#[derive(Clone, Debug)]
pub struct Limit<'r> {
    pub kind: Kind,
    pub range: Range,
    /// The last rule that applied. `None` if the answer comes from an item's own settings.
    pub rule: Option<&'r Rule>,
    /// Which rule set each value of `range`, as a later rule may set only some of them.
    pub min_rule: Option<&'r Rule>,
    pub opt_rule: Option<&'r Rule>,
    pub max_rule: Option<&'r Rule>,
    /// Where the answer comes from if not from a rule: `pad`, `zone`, `board minimum`.
    pub from: String,
    pub disallow: Disallow,
    pub zone_connection: Option<ZoneConnection>,
    pub options: Options,
    /// Whether the minimum comes from the board's own settings and not from a custom rule.
    pub is_implicit: bool,
    /// For [`Kind::ReturnPath`] and [`Kind::Assertion`]: the constraint itself.
    pub constraint: Option<&'r Constraint>,
}

impl<'r> Limit<'r> {
    pub(crate) fn new(kind: Kind) -> Limit<'r> {
        Limit {
            kind,
            range: Range::default(),
            rule: None,
            min_rule: None,
            opt_rule: None,
            max_rule: None,
            from: String::new(),
            disallow: Disallow::NONE,
            zone_connection: None,
            options: Options::default(),
            is_implicit: false,
            constraint: None,
        }
    }

    /// The answer of a rule that sets no value.
    pub fn of(kind: Kind, rule: &'r Rule) -> Limit<'r> {
        Limit { rule: Some(rule), ..Limit::new(kind) }
    }

    /// How reports name the source of the answer.
    pub fn title(&self) -> String {
        self.rule.map_or_else(|| self.from.clone(), Rule::title)
    }

    pub fn severity(&self) -> Severity {
        self.rule.map_or(Severity::Undefined, |r| r.severity)
    }

    /// The minimum, or 0 if there is none.
    pub fn min(&self) -> Nm {
        self.range.min.unwrap_or(0)
    }
}

