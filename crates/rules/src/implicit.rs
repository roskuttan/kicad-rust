//! The rules that a board has without a rule file: its setup, net classes and keepout areas.

use crate::expr::{Expr, Units};

use crate::kind::Kind;
use crate::netclass::{NetClass, Size};
use crate::settings::Settings;
use crate::rule::{Constraint, Disallow, Range, Rule, Source};
use ecad_board::{Board, Footprint, Layer, LayerSet, Zone};
use ecad_geom::Nm;
use std::collections::BTreeMap;
use std::sync::Arc;

pub(crate) struct Implicit {
    pub rules: Vec<Rule>,
    /// Whether the nets of some pair may be closer to each other than to others.
    pub has_pair_clearances: bool,
}

/// `used` are the classes of the board's nets.
pub(crate) fn rules(board: &Board, settings: &Settings, used: &[Arc<NetClass>]) -> Implicit {
    let combined = used.iter().filter(|c| c.parts.len() > 1).map(|c| (c.name.as_str(), &**c));
    let combined: BTreeMap<&str, &NetClass> = combined.collect();
    let classes = std::iter::once(&*settings.net_classes.default);
    let classes = classes.chain(settings.net_classes.classes.values().map(|c| &**c));
    let classes: Vec<&NetClass> = classes.chain(combined.into_values()).collect();

    let mut all = Implicit { rules: Vec::new(), has_pair_clearances: false };
    all.add_setup(settings);
    all.add_classes(&classes, settings);
    classes.iter().for_each(|c| all.add_tuning_profile(c, settings));
    all.rules.extend(board.zones.iter().filter_map(|z| keepout(z, None)));
    for f in &board.footprints {
        all.rules.extend(f.zones.iter().filter_map(|z| keepout(z, Some(f))));
    }
    all
}

fn when(rule: &mut Rule, condition: String) {
    let parsed = Expr::parse(&condition, Units::Wanted);
    // Class names are the only foreign text in here, and they are escaped.
    rule.condition = Some(parsed.unwrap_or(Expr::Number(0.0, None)));
    rule.condition_text = condition;
}

impl Implicit {
    fn add_setup(&mut self, settings: &Settings) {
        let s = &settings.setup;
        let mut add = |name: &str, layers: Option<LayerSet>, constraints: Vec<Constraint>| {
            let name = format!("board setup constraints{name}");
            self.rules.push(Rule { layers, constraints, ..Rule::implicit(name, Source::BoardSetup) });
        };
        let min = Constraint::min;
        let silk = Some(LayerSet::of(&[Layer::F_SILK, Layer::B_SILK]));
        add(
            "",
            None,
            vec![
                min(Kind::TrackWidth, s.track_width),
                min(Kind::ConnectionWidth, s.connection_width),
                min(Kind::HoleSize, s.hole_size),
                min(Kind::AnnularWidth, s.annular_width),
                min(Kind::ViaDiameter, s.via_diameter),
                min(Kind::HoleToHole, s.hole_to_hole),
            ],
        );
        add(" zone fill strategy", None, vec![min(Kind::MinResolvedSpokes, s.thermal_spokes)]);
        add(" silk", silk, vec![min(Kind::SilkClearance, s.silk_clearance)]);
        add(" silk text height", silk, vec![min(Kind::TextHeight, s.text_height)]);
        add(" silk line width", silk, vec![min(Kind::LineWidth, s.silk_line_width)]);
        add(" hole", None, vec![min(Kind::HoleClearance, s.hole_clearance)]);
        add(" edge", None, vec![min(Kind::EdgeClearance, s.edge_clearance)]);
        add(" courtyard", None, vec![Constraint::new(Kind::CourtyardClearance)]);
        let microvia = vec![min(Kind::HoleSize, s.microvia_drill), min(Kind::ViaDiameter, s.microvia_diameter)];
        add(" micro-via", None, microvia);
        when(self.rules.last_mut().expect("just added"), "A.Via_Type == 'Micro'".to_owned());

        let mut barcode = Rule::implicit("barcode visual separation default", Source::BoardSetup);
        barcode.constraints.push(min(Kind::PhysicalClearance, 1_000_000));
        when(&mut barcode, "A.Type == 'Barcode'".to_owned());
        self.rules.push(barcode);
    }

    fn add_classes(&mut self, classes: &[&NetClass], settings: &Settings) {
        let s = &settings.setup;
        let mut general = Vec::new();
        let mut special = Vec::new();
        for class in classes {
            let Some(quoted) = quoted(&class.name) else { continue };
            let rule = |size: Size, suffix: &str, and: &str, constraint: Constraint| {
                let name = format!("netclass '{}'{suffix}", class.source(size));
                let mut rule = Rule::implicit(name, Source::NetClass(class.name.clone()));
                when(&mut rule, format!("A.hasExactNetclass({quoted}){and}"));
                rule.constraints.push(constraint);
                rule
            };
            let clearance = class.get(Size::Clearance);
            if let Some(v) = clearance {
                general.push(rule(Size::Clearance, "", "", Constraint::min(Kind::Clearance, v)));
            }
            if let Some(v) = class.get(Size::TrackWidth) {
                let width = Constraint::min_opt(Kind::TrackWidth, s.track_width, v);
                general.push(rule(Size::TrackWidth, "", "", width));
            }
            if let Some(v) = class.get(Size::PairWidth) {
                let width = Constraint::min_opt(Kind::TrackWidth, s.track_width, v);
                special.push(rule(Size::PairWidth, " diff pair", " && A.inDiffPair('*')", width));
            }
            if let Some(gap) = class.get(Size::PairGap) {
                let range = Constraint::min_opt(Kind::PairGap, s.clearance, gap);
                special.push(rule(Size::PairGap, "", "", range));
                // A narrower gap wins over the class's clearance.
                if clearance.is_some_and(|c| gap < c) {
                    let clearance = Constraint::min(Kind::Clearance, gap);
                    let coupled = " && AB.isCoupledDiffPair()";
                    special.push(rule(Size::PairGap, " diff pair", coupled, clearance));
                    self.has_pair_clearances = true;
                }
            }
            const PLAIN: &str = " && A.Via_Type != 'Micro'";
            const MICRO: &str = " && A.Via_Type == 'Micro'";
            for (size, suffix, and, kind, min) in [
                (Size::ViaDiameter, "", PLAIN, Kind::ViaDiameter, s.via_diameter),
                (Size::ViaDrill, "", PLAIN, Kind::HoleSize, s.hole_size),
                (Size::MicroviaDiameter, " uvia", MICRO, Kind::ViaDiameter, s.microvia_diameter),
                (Size::MicroviaDrill, " uvia", MICRO, Kind::HoleSize, s.microvia_drill),
            ] {
                if let Some(v) = class.get(size) {
                    special.push(rule(size, suffix, and, Constraint::min_opt(kind, min, v)));
                }
            }
        }
        // The last rule that fits wins, so between two classes the larger clearance does.
        general.sort_by_key(|r| r.constraints[0].range.min);
        self.rules.append(&mut general);
        self.rules.append(&mut special);
    }

    fn add_tuning_profile(&mut self, class: &NetClass, settings: &Settings) {
        let (Some(name), Some(quoted)) = (class.tuning_profile(), quoted(&class.name)) else { return };
        let Some(profile) = settings.tuning_profiles.iter().find(|p| p.name == name) else { return };
        let severity = settings.severity("tuning_profile_track_geometries");
        for entry in profile.layers.iter().filter(|l| l.width > 0) {
            let Some(layer) = entry.layer else { continue };
            let mut add = |and: &str, constraint: Constraint| {
                let source = Source::TuningProfile(class.name.clone());
                let mut rule = Rule::implicit(format!("tuning profile '{name}'"), source);
                rule.severity = severity;
                let layer = layer.name();
                when(&mut rule, format!("A.hasExactNetclass({quoted}) && A.Layer == '{layer}'{and}"));
                rule.constraints.push(constraint);
                self.rules.push(rule);
            };
            let exactly = |kind, v: Nm, min| {
                let range = Range { min: Some(v.max(min)), opt: Some(v), max: Some(v) };
                Constraint { range, ..Constraint::new(kind) }
            };
            let width = exactly(Kind::TrackWidth, entry.width, settings.setup.track_width);
            if !profile.differential {
                add("", width);
            } else if entry.gap > 0 {
                const IN_PAIR: &str = " && A.inDiffPair('*')";
                add(IN_PAIR, width);
                add(IN_PAIR, exactly(Kind::PairGap, entry.gap, settings.setup.clearance));
                if class.get(Size::Clearance).is_some_and(|c| entry.gap < c) {
                    add(" && AB.isCoupledDiffPair()", Constraint::min(Kind::Clearance, entry.gap));
                }
            }
        }
    }
}

/// A class name as text in a condition. There is no way to write a backslash at the end.
fn quoted(name: &str) -> Option<String> {
    (!name.ends_with('\\')).then(|| format!("'{}'", name.replace('\'', "\\'")))
}

fn keepout(z: &Zone, footprint: Option<&Footprint>) -> Option<Rule> {
    let k = z.keepout?;
    let mut disallow = Disallow::NONE;
    for (is_set, what) in [
        (k.tracks, Disallow::TRACKS),
        (k.vias, Disallow::VIAS),
        (k.pads, Disallow::PADS),
        (k.copper, Disallow::ZONES),
        (k.footprints, Disallow::FOOTPRINTS),
    ] {
        if is_set {
            disallow |= what;
        }
    }
    if !disallow.any() {
        return None;
    }
    let mut name = "keepout area".to_owned();
    if !z.name.is_empty() {
        name += &format!(" '{}'", z.name);
    }
    if let Some(f) = footprint {
        let reference = f.reference();
        name += " of ";
        name += if reference.is_empty() { "<i>unannotated footprint </i>" } else { reference };
    }
    let mut rule = Rule::implicit(name, Source::Keepout(z.node));
    rule.layers = Some(z.layers);
    rule.constraints.push(Constraint { disallow, ..Constraint::new(Kind::Disallow) });
    Some(rule)
}

