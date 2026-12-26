use crate::board::{Board, Copper, Pad, PadKind, Stack};
use ecad_board::{Layer, LayerSet};
use ecad_geom::Nm;
use std::collections::HashMap;

/// What a design demands of its board.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Rules {
    pub minimum: Minimum,
    /// The first one is for all nets without another class.
    pub classes: Vec<NetClass>,
    /// Classes of parts by their designators, for rules that speak of them. This is for designs
    /// with a schematic, from which the board would lose its own.
    pub part_classes: Vec<(String, Vec<String>)>,
    /// Weakest first, as KiCad wants them.
    pub custom: Vec<Rule>,
    /// The lengths of nets leave out the way through vias.
    pub flat_lengths: bool,
    /// For people who read the file, such as rules that cannot be said here. Each has some lines.
    pub remarks: Vec<Vec<String>>,
}

/// Limits that hold everywhere. What is `None` keeps the usual value.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Minimum {
    pub clearance: Option<Nm>,
    pub track_width: Option<Nm>,
    pub via_diameter: Option<Nm>,
    pub hole: Option<Nm>,
    pub annular_ring: Option<Nm>,
    pub hole_to_hole: Option<Nm>,
    pub hole_clearance: Option<Nm>,
    pub edge_clearance: Option<Nm>,
    pub silk_clearance: Option<Nm>,
    pub microvia_diameter: Option<Nm>,
    pub microvia_hole: Option<Nm>,
}

impl Minimum {
    /// For limits that the other program does not have: lowers the usual ones to what is on the
    /// board already.
    pub fn allow_present(&mut self, board: &Board) {
        let pads = || board.footprints.iter().flat_map(|f| &f.pads);
        let ring = |pad: &Pad| {
            let hole = pad.hole.filter(|_| pad.kind == PadKind::ThroughHole)?.size;
            let Stack::Same(Copper { size, .. }) = &pad.copper else { return None };
            Some((size.x - hole.x).min(size.y - hole.y) / 2)
        };
        let vias = &board.vias;
        let rings = vias.iter().map(|v| (v.size - v.hole) / 2).chain(pads().filter_map(ring));
        let holes = pads().filter_map(|p| p.hole).map(|h| h.size.x.min(h.size.y));
        let holes = holes.chain(vias.iter().map(|v| v.hole));
        let lower = |limit: &mut Option<Nm>, usual: Nm, least: Option<Nm>| {
            if let Some(least) = least.filter(|l| limit.is_none() && *l < usual) {
                *limit = Some(least.max(0));
            }
        };
        lower(&mut self.annular_ring, 100_000, rings.min());
        lower(&mut self.hole, 300_000, holes.min());
        lower(&mut self.via_diameter, 500_000, vias.iter().map(|v| v.size).min());
    }
}

/// Sizes for new tracks and vias of some nets. What is `None` comes from the default class.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct NetClass {
    pub name: String,
    pub clearance: Option<Nm>,
    pub track_width: Option<Nm>,
    pub via_diameter: Option<Nm>,
    pub via_hole: Option<Nm>,
    pub microvia_diameter: Option<Nm>,
    pub microvia_hole: Option<Nm>,
    pub pair_width: Option<Nm>,
    pub pair_gap: Option<Nm>,
    pub nets: Vec<String>,
}

/// A rule in KiCad's own rule language.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Rule {
    pub name: String,
    /// Empty for a rule about everything.
    pub condition: String,
    pub layer: RuleLayer,
    pub constraints: Vec<Constraint>,
    /// Lines above the rule for people to read.
    pub comments: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum RuleLayer {
    #[default]
    All,
    Outer,
    Inner,
    One(Layer),
}

/// `kind` is KiCad's word, such as `clearance`.
#[derive(Clone, PartialEq, Debug)]
pub struct Constraint {
    pub kind: String,
    pub min: Option<Nm>,
    pub opt: Option<Nm>,
    pub max: Option<Nm>,
    /// For constraints without lengths, such as `disallow track`.
    pub words: Vec<String>,
}

impl Constraint {
    pub fn min(kind: &str, min: Nm) -> Constraint {
        Constraint {
            kind: kind.to_owned(),
            min: Some(min),
            opt: None,
            max: None,
            words: Vec::new(),
        }
    }

    pub fn range(kind: &str, min: Option<Nm>, opt: Option<Nm>, max: Option<Nm>) -> Constraint {
        Constraint { kind: kind.to_owned(), min, opt, max, words: Vec::new() }
    }

    pub fn words(kind: &str, words: &[&str]) -> Constraint {
        let words = words.iter().map(|w| (*w).to_owned()).collect();
        Constraint { kind: kind.to_owned(), min: None, opt: None, max: None, words }
    }
}

impl RuleLayer {
    /// The narrowest that covers all of `layers`.
    pub fn covering(layers: LayerSet) -> RuleLayer {
        match layers.len() {
            1 => layers.iter().next().map_or(RuleLayer::All, RuleLayer::One),
            _ if layers == LayerSet::of(&[Layer::F_CU, Layer::B_CU]) => RuleLayer::Outer,
            _ => RuleLayer::All,
        }
    }
}

/// How much it matters if a check finds something.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Severity {
    Error,
    Warning,
    Ignore,
}

impl Severity {
    pub fn word(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Ignore => "ignore",
        }
    }
}

/// Whether KiCad takes two nets for a differential pair. It goes by their names.
pub fn is_pair(a: &str, b: &str) -> bool {
    let twin = |s: &str| {
        let mut letters: Vec<char> = s.chars().collect();
        let at = letters.iter().rposition(|c| !c.is_ascii_digit() && *c != '_')?;
        letters[at] = match letters[at] {
            '+' => '-',
            '-' => '+',
            'P' => 'N',
            'N' => 'P',
            _ => return None,
        };
        Some(letters.into_iter().collect::<String>())
    };
    twin(a).is_some_and(|t| t == b)
}

impl Rules {
    /// Follows nets that have other names now, from the old ones to the new ones.
    pub fn rename_nets(&mut self, new: &HashMap<String, String>) {
        let quoted = |name: &str| name.replace('\\', "\\\\").replace('\'', "\\'");
        for name in self.classes.iter_mut().flat_map(|c| &mut c.nets) {
            if let Some(new) = new.get(name) {
                name.clone_from(new);
            }
        }
        const NET: &str = ".NetName == '";
        let new: HashMap<String, String> =
            new.iter().map(|(old, new)| (quoted(old), quoted(new))).collect();
        for rule in self.custom.iter_mut().filter(|r| r.condition.contains(NET)) {
            let mut parts = rule.condition.split(NET);
            let mut out = parts.next().unwrap_or_default().to_owned();
            for part in parts {
                let mut escaped = false;
                let end = part.find(|c| {
                    let is_end = c == '\'' && !escaped;
                    escaped = c == '\\' && !escaped;
                    is_end
                });
                let (name, rest) = part.split_at(end.unwrap_or(part.len()));
                out += NET;
                out += new.get(name).map_or(name, String::as_str);
                out += rest;
            }
            rule.condition = out;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairs_by_name() {
        assert!(is_pair("USB_DP", "USB_DN") && is_pair("/D+", "/D-") && is_pair("CK_P0", "CK_N0"));
        assert!(!is_pair("USB_DP", "USB_DM") && !is_pair("AP", "BN") && !is_pair("", "P"));
        assert!(!is_pair("CLK", "CLKB"));
    }

    #[test]
    fn rules_follow_their_nets() {
        let class = NetClass { nets: vec!["A".into(), "B".into()], ..NetClass::default() };
        let condition = r"A.NetName == 'A' && B.NetName == 'it\'s' || A.NetClass == 'A'";
        let rule = Rule { condition: condition.into(), ..Rule::default() };
        let mut rules = Rules { classes: vec![class], custom: vec![rule], ..Rules::default() };
        let new = [("A", "/A"), ("it's", "/it's")].map(|(a, b)| (a.to_owned(), b.to_owned()));
        rules.rename_nets(&new.into());
        assert_eq!(rules.classes[0].nets, ["/A", "B"]);
        let wanted = r"A.NetName == '/A' && B.NetName == '/it\'s' || A.NetClass == 'A'";
        assert_eq!(rules.custom[0].condition, wanted);
    }
}
