//! Net classes and rules. A set of rules is for all nets, for a class, for a net, or for what is
//! between two of them, and can be for one layer only.

use super::draw::length;
use super::Converter;
use crate::design::{RuleKind, RuleSet, Scope};
use ecad_geom::Nm;
use ecad_import::board::PadKind;
use ecad_import::rules::{Constraint, Minimum, RuleLayer};
use ecad_import::{Level, NetClass, Rule, Rules, is_pair};
use std::collections::{BTreeMap, HashSet};

/// Distances by the kinds of things between which they are.
const PAIRS: [(&str, Thing, Thing); 15] = [
    ("TRACK_TO_TRACK", Track, Track),
    ("VIA_TO_TRACK", Via, Track),
    ("VIA_TO_VIA", Via, Via),
    ("PAD_TO_TRACK", Hole, Track),
    ("PAD_TO_VIA", Hole, Via),
    ("PAD_TO_PAD", Hole, Hole),
    ("SMD_TO_TRACK", Smd, Track),
    ("SMD_TO_VIA", Smd, Via),
    ("SMD_TO_PAD", Smd, Hole),
    ("SMD_TO_SMD", Smd, Smd),
    ("COPPER_TO_TRACK", Copper, Track),
    ("COPPER_TO_VIA", Copper, Via),
    ("COPPER_TO_PAD", Copper, Hole),
    ("COPPER_TO_SMD", Copper, Smd),
    ("COPPER_TO_COPPER", Copper, Copper),
];

/// Nets may be this long if nobody has set a limit: 50 inches.
const LONGEST: f64 = 1.26e9;

/// So many exceptions show that a check was off.
const MANY: usize = 10;

const OWN_PADS: &str = "B.Type == 'Pad' && A.Parent == B.Parent";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Thing {
    Track,
    Via,
    Hole,
    Smd,
    Copper,
}

use Thing::*;

impl Thing {
    fn condition(self, o: &str) -> String {
        match self {
            Track => format!("{o}.Type == 'Track'"),
            Via => format!("{o}.Type == 'Via'"),
            Hole => format!("{o}.Type == 'Pad' && {o}.Pad_Type == 'Through-hole'"),
            Smd => format!("{o}.Type == 'Pad' && {o}.Pad_Type == 'SMD'"),
            Copper => format!("{o}.Type == 'Zone'"),
        }
    }
}

type Distances = [Nm; PAIRS.len()];

fn quoted(name: &str) -> String {
    format!("'{}'", name.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn millimetres(v: Nm) -> String {
    format!("{} mm", ecad_geom::format_mm(v))
}

/// The value that most of them have, and the larger one of two.
fn most(all: &Distances) -> Nm {
    let count = |v: Nm| all.iter().filter(|o| **o == v).count();
    all.iter().copied().max_by_key(|v| (count(*v), *v)).unwrap_or(0)
}

/// Rules for the distances of some things: one for the usual distance, and one for each other
/// value.
fn distance_rules(
    name: &str,
    who: &str,
    layer: RuleLayer,
    all: &Distances,
    with_usual: bool,
    out: &mut Vec<Rule>,
) {
    let usual = most(all);
    let mut add = |name: String, condition: String, v: Nm| {
        out.push(Rule {
            name,
            condition,
            layer,
            constraints: vec![Constraint::min("clearance", v)],
            ..Rule::default()
        });
    };
    if with_usual {
        add(name.to_owned(), who.to_owned(), usual);
    }
    let mut values: Vec<Nm> = all.iter().copied().filter(|v| *v != usual).collect();
    values.sort_unstable();
    values.dedup();
    for v in values {
        let own = PAIRS.iter().zip(all).filter(|(_, d)| **d == v);
        let own = own.map(|((_, a, b), _)| format!("({} && {})", a.condition("A"), b.condition("B")));
        let own = own.collect::<Vec<_>>().join(" || ");
        let condition = if who.is_empty() { own } else { format!("{who} && ({own})") };
        add(format!("{name} {}", millimetres(v)), condition, v);
    }
}

/// What a set of rules is for.
#[derive(Clone, PartialEq, Debug)]
struct For {
    name: String,
    condition: String,
    /// Sets for less are stronger.
    rank: u8,
}

impl Converter<'_> {
    fn scope(&self, s: &Scope, o: &str) -> Option<(String, String)> {
        Some(match s {
            Scope::Class(c) => (c.clone(), format!("{o}.hasNetclass({})", quoted(c))),
            Scope::Net(n) => {
                let name = &self.board.nets[*self.nets.get(n.as_str())?];
                (name.clone(), format!("{o}.NetName == {}", quoted(name)))
            }
            Scope::Part(p) => (p.clone(), format!("{o}.memberOfFootprint({})", quoted(p))),
            _ => return None,
        })
    }

    /// `None` for things that rules of KiCad cannot speak of.
    fn reach(&self, r: &RuleSet) -> Option<For> {
        let one = |all: &[Scope]| match all {
            [] | [Scope::All] => Some(None),
            [one] => Some(Some(one.clone())),
            _ => None,
        };
        let rank = |s: &Scope| match s {
            Scope::Class(_) => 1,
            Scope::Net(_) => 2,
            _ => 3,
        };
        Some(match (one(&r.of)?, one(&r.against)?) {
            (None, None) => For { name: "All nets".to_owned(), condition: String::new(), rank: 0 },
            (Some(s), None) | (None, Some(s)) => {
                let ((name, a), (_, b)) = (self.scope(&s, "A")?, self.scope(&s, "B")?);
                For { name, condition: format!("({a} || {b})"), rank: rank(&s) }
            }
            (Some(s), Some(t)) => {
                let ((one, a), (two, b)) = (self.scope(&s, "A")?, self.scope(&t, "B")?);
                let condition = format!("({a} && {b})");
                For { name: format!("{one} to {two}"), condition, rank: 4 }
            }
        })
    }

    pub fn rules(&mut self) -> Rules {
        let design = self.design;
        let mut out = Rules { flat_lengths: true, ..Rules::default() };
        let is_all = |s: &[Scope]| matches!(s, [] | [Scope::All]);
        let usual = |kind: RuleKind| {
            let own = |r: &&RuleSet| {
                r.kind == kind && r.layer == 0 && is_all(&r.of) && is_all(&r.against)
            };
            design.rules.iter().find(own)
        };
        let nm = |r: Option<&RuleSet>, key: &str| r.and_then(|r| r.length(key)).map(length);
        let clearance = usual(RuleKind::Clearance);
        let distances = |r: &RuleSet, base: &Distances| -> Distances {
            std::array::from_fn(|i| r.length(PAIRS[i].0).map_or(base[i], length))
        };
        let base = clearance.map(|r| distances(r, &[0; PAIRS.len()]));

        // Classes. A net with a width of its own needs one, too.
        let mut classes: Vec<NetClass> = vec![NetClass {
            name: "Default".to_owned(),
            clearance: base.as_ref().map(most),
            track_width: nm(clearance, "REC_TRACK_WIDTH").filter(|w| *w > 0),
            ..NetClass::default()
        }];
        let ours = |nets: &[String]| -> Vec<String> {
            let known = nets.iter().filter_map(|n| self.nets.get(n.as_str()));
            known.map(|n| self.board.nets[*n].clone()).collect()
        };
        for (name, nets) in &design.classes {
            classes.push(NetClass { name: name.clone(), nets: ours(nets), ..NetClass::default() });
        }
        for r in design.rules.iter().filter(|r| r.layer == 0 && is_all(&r.against)) {
            let name = match &r.of[..] {
                [Scope::Class(c)] => c.clone(),
                [Scope::Net(n)] => match self.nets.get(n.as_str()) {
                    Some(net) => self.board.nets[*net].clone(),
                    None => continue,
                },
                s if is_all(s) => "Default".to_owned(),
                _ => continue,
            };
            let at = classes.iter().position(|c| c.name == name).unwrap_or_else(|| {
                let nets = vec![name.clone()];
                classes.push(NetClass { name, nets, ..NetClass::default() });
                classes.len() - 1
            });
            let c = &mut classes[at];
            match r.kind {
                RuleKind::Clearance => {
                    let width = r.length("REC_TRACK_WIDTH").map(length).filter(|w| *w > 0);
                    c.track_width = c.track_width.or(width);
                    if let Some(base) = &base {
                        c.clearance = Some(most(&distances(r, base)));
                    }
                }
                RuleKind::Route => {
                    let kind = r.words("VALID_VIA_TYPE").next();
                    let kind = kind.and_then(|k| design.vias.iter().find(|v| v.name == k));
                    if let Some(v) = kind.filter(|v| v.stack.drill > 0.0) {
                        let size = v.stack.rows.iter().map(|r| length(r.size)).max();
                        c.via_diameter = size.filter(|s| *s > length(v.stack.drill));
                        c.via_hole = c.via_diameter.map(|_| length(v.stack.drill));
                    }
                }
                RuleKind::HighSpeed => {}
            }
        }

        if let Some(base) = &base {
            self.distances(base, &distances, &classes, &mut out.custom);
        }
        self.widths(&classes, &mut out.custom);
        self.speeds(usual(RuleKind::HighSpeed), &mut out.custom);
        self.twins(&mut classes, &mut out.custom);

        let least = |keys: &[&str]| {
            keys.iter().filter_map(|k| nm(clearance, k)).filter(|v| *v > 0).min()
        };
        let edge = least(&["OUTLINE_TO_TRACK", "OUTLINE_TO_VIA", "OUTLINE_TO_PAD", "OUTLINE_TO_SMD"]);
        let mut apart = nm(clearance, "DRILL_TO_DRILL").unwrap_or(0);
        let (many, closest) = self.board.close_holes(apart);
        if many >= MANY {
            let text = "Many holes are closer to each other than the rule says, so it now allows them";
            let what = format!("{} instead of {}", millimetres(closest), millimetres(apart));
            self.report.item(Level::Changed, text, what);
            apart = closest;
        }
        let lowest = out.custom.iter().flat_map(|r| &r.constraints).filter(|c| c.kind == "clearance");
        let lowest = lowest.filter_map(|c| c.min).chain(classes.iter().filter_map(|c| c.clearance));
        let thinnest = self.board.tracks.iter().map(|t| t.width);
        let thinnest = thinnest.chain(nm(clearance, "MIN_TRACK_WIDTH").filter(|w| *w > 0)).min();
        out.minimum = Minimum {
            clearance: Some(lowest.min().unwrap_or(0)),
            track_width: thinnest,
            hole_to_hole: Some(apart),
            hole_clearance: Some(0),
            edge_clearance: Some(edge.unwrap_or(0)),
            ..Minimum::default()
        };
        self.holes(least(&["DRILL_TO_TRACK", "DRILL_TO_VIA", "DRILL_TO_COPPER"]), &mut out.custom);
        let own = base.map_or(0, |b| b[5].max(b[8]).max(b[9]));
        let mut add = |name: &str, condition: String, constraint: Constraint| {
            out.custom.push(Rule {
                name: name.to_owned(),
                condition,
                constraints: vec![constraint],
                ..Rule::default()
            });
        };
        if let Some(v) = self.board.closest_own_pads(own) {
            let condition = format!("A.Type == 'Pad' && {OWN_PADS}");
            add("Pads in one part", condition, Constraint::min("clearance", v));
            let text = "Pads of the same part are closer to each other than others may be, so they have a rule of their own";
            self.report.item(Level::Info, text, millimetres(v));
        }
        if let Some(v) = self.board.closest_pad_to_edge(edge.unwrap_or(0)) {
            add("Pads at the edge", "A.Type == 'Pad'".to_owned(), Constraint::min("edge_clearance", v));
            let text = "Pads are closer to the edge of the board than tracks may be, so they have a rule of their own";
            self.report.item(Level::Info, text, millimetres(v));
        }
        if let Some(v) = nm(clearance, "BODY_TO_BODY").filter(|v| *v > 0) {
            add("Room between parts", String::new(), Constraint::min("courtyard_clearance", v));
        }
        let same = |r: &RuleSet| {
            r.values.iter().any(|(k, _)| k.starts_with("SAME_NET") && r.length(k) > Some(0.0))
        };
        if design.rules.iter().any(same) {
            let text = "Distances between things of the same net, which KiCad does not check";
            self.report.add(Level::Lost, text);
        }
        out.classes = classes;
        out
    }

    /// Rules for all distances that classes cannot say.
    fn distances(
        &mut self,
        base: &Distances,
        read: &dyn Fn(&RuleSet, &Distances) -> Distances,
        classes: &[NetClass],
        out: &mut Vec<Rule>,
    ) {
        let design = self.design;
        // Those for all layers and for one, by what they are for.
        let mut all: Vec<(For, BTreeMap<i32, Distances>)> = Vec::new();
        for r in design.rules.iter().filter(|r| r.kind == RuleKind::Clearance) {
            let Some(who) = self.reach(r) else {
                let text = "Distances for groups of pins, connections or footprints";
                let what = format!("{:?} to {:?}", r.of, r.against);
                self.report.item(Level::Lost, text, what);
                continue;
            };
            if r.layer != 0 && self.layers.copper(r.layer).is_none() {
                continue;
            }
            let own = read(r, base);
            match all.iter_mut().find(|a| a.0 == who) {
                Some((_, layers)) => _ = layers.insert(r.layer, own),
                None => all.push((who, BTreeMap::from([(r.layer, own)]))),
            }
        }
        let is_even = |d: &Distances| d.iter().all(|v| *v == d[0]);
        // Rules are stronger than classes, so classes are only enough if there is nothing else.
        let only_larger = all.iter().all(|(w, layers)| {
            let only = layers.len() == 1 && layers.contains_key(&0);
            w.rank <= 2 && only && layers.values().all(|d| is_even(d) && d[0] >= base[0])
        });
        if only_larger && is_even(base) {
            return;
        }
        let in_class = |name: &str| {
            classes.iter().any(|c| c.name != name && c.nets.iter().any(|n| n == name))
        };
        let mut found: Vec<(u8, Nm, Vec<Rule>)> = Vec::new();
        for (who, layers) in &all {
            let whole = layers.get(&0).unwrap_or(base);
            for (n, own) in layers {
                let mut rules = Vec::new();
                let layer = self.layers.copper(*n).map_or(RuleLayer::All, RuleLayer::One);
                // What says nothing new only matters if it is an exception of something else.
                let is_new = match (n, who.rank) {
                    (0, 0) => true,
                    (0, 1) => own != base,
                    (0, 2) => own != base || in_class(&who.name),
                    (0, _) => true,
                    _ => own != whole,
                };
                if !is_new {
                    continue;
                }
                let name = match n {
                    0 => who.name.clone(),
                    _ => format!("{} on {}", who.name, self.board_layer(*n)),
                };
                let with_usual = (*n, who.rank) != (0, 0);
                distance_rules(&name, &who.condition, layer, own, with_usual, &mut rules);
                found.push((who.rank * 2 + u8::from(*n != 0), most(own), rules));
            }
        }
        // The last one counts, so those for less come later, and larger distances after smaller.
        found.sort_by_key(|f| (f.0, f.1));
        out.extend(found.into_iter().flat_map(|f| f.2));
    }

    fn board_layer(&self, n: i32) -> String {
        self.layers.copper(n).map_or_else(|| n.to_string(), |l| l.name().to_owned())
    }

    /// How thin and how wide tracks may be.
    fn widths(&mut self, classes: &[NetClass], out: &mut Vec<Rule>) {
        let design = self.design;
        let mut found: Vec<(u8, Rule)> = Vec::new();
        for r in design.rules.iter().filter(|r| r.kind == RuleKind::Clearance) {
            let against_all = matches!(&r.against[..], [] | [Scope::All]);
            let Some(who) = self.reach(r).filter(|w| w.rank <= 2 && against_all) else { continue };
            let get = |key: &str| r.length(key).map(length).filter(|v| *v > 0);
            let (min, max) = (get("MIN_TRACK_WIDTH"), get("MAX_TRACK_WIDTH"));
            let layer = match r.layer {
                0 => RuleLayer::All,
                n => match self.layers.copper(n) {
                    Some(l) => RuleLayer::One(l),
                    None => continue,
                },
            };
            if min.is_none() && max.is_none() {
                continue;
            }
            let own: Option<HashSet<&str>> = match who.rank {
                0 => None,
                1 => classes.iter().find(|c| c.name == who.name).map(|c| {
                    c.nets.iter().map(String::as_str).collect()
                }),
                _ => Some(HashSet::from([who.name.as_str()])),
            };
            // Nets with rules of their own don't count for those of all nets.
            let others: HashSet<&str> =
                classes.iter().skip(1).flat_map(|c| &c.nets).map(String::as_str).collect();
            let tracks = self.board.tracks.iter().filter(|t| {
                let net = self.board.nets[t.net].as_str();
                let on = matches!(layer, RuleLayer::All) || layer == RuleLayer::One(t.layer);
                on && own.as_ref().map_or(!others.contains(net), |o| o.contains(net))
            });
            let there: Vec<Nm> = tracks.map(|t| t.width).collect();
            let low = min.map(|m| there.iter().copied().fold(m, Nm::min));
            let high = max.map(|m| there.iter().copied().fold(m, Nm::max));
            let place = match r.layer {
                0 => String::new(),
                n => format!(" on {}", self.board_layer(n)),
            };
            let name = format!("Widths of {}{place}", who.name.replace("All nets", "all nets"));
            if (low, high) != (min, max) {
                let text = "Tracks are thinner or wider than the rule for their nets, so it now allows them";
                self.report.item(Level::Changed, text, name.as_str());
            }
            let condition = match who.rank {
                0 => String::new(),
                1 => format!("A.hasNetclass({})", quoted(&who.name)),
                _ => format!("A.NetName == {}", quoted(&who.name)),
            };
            let constraints = vec![Constraint::range("track_width", low, None, high)];
            let rule = Rule { name, condition, layer, constraints, ..Rule::default() };
            found.push((who.rank * 2 + u8::from(r.layer != 0), rule));
        }
        found.sort_by_key(|f| f.0);
        // One for less that says the same as that for all is not needed.
        let first = found.first().filter(|f| f.0 == 0).map(|f| f.1.constraints.clone());
        if found.iter().all(|f| Some(&f.1.constraints) == first.as_ref()) {
            found.truncate(1);
        }
        out.extend(found.into_iter().map(|f| f.1));
    }

    /// Lengths. All others of these rules have nothing like them here.
    fn speeds(&mut self, usual: Option<&RuleSet>, out: &mut Vec<Rule>) {
        let design = self.design;
        for r in design.rules.iter().filter(|r| r.kind == RuleKind::HighSpeed) {
            let min = r.length("MIN_LENGTH").filter(|v| *v > 0.0).map(length);
            let max = r.length("MAX_LENGTH").filter(|v| *v > 0.0 && *v < LONGEST).map(length);
            let Some(who) = self.reach(r) else {
                let text = "Rules for lengths and speed of groups of pins, connections or footprints";
                self.report.item(Level::Lost, text, format!("{:?}", r.of));
                continue;
            };
            if min.is_some() || max.is_some() {
                out.push(Rule {
                    name: format!("Length of {}", who.name),
                    condition: who.condition.replace("(A.", "A.").split(" || ").next().unwrap_or_default().to_owned(),
                    constraints: vec![Constraint::range("length", min, None, max)],
                    ..Rule::default()
                });
            }
            let differs = |u: &RuleSet| {
                let own = |v: &&(String, crate::design::Value)| {
                    !matches!(v.0.as_str(), "MIN_LENGTH" | "MAX_LENGTH") && !u.values.contains(v)
                };
                r.values.iter().any(|v| own(&v))
            };
            if who.rank > 0 && usual.is_some_and(differs) {
                let text = "Rules for delays, stubs and nets beside each other";
                self.report.item(Level::Lost, text, who.name.as_str());
            }
        }
    }

    /// The two nets of a pair are closer to each other than to all others.
    fn twins(&mut self, classes: &mut Vec<NetClass>, out: &mut Vec<Rule>) {
        let design = self.design;
        for t in &design.twins {
            let find = |n: &String| self.nets.get(n.as_str()).map(|n| self.board.nets[*n].clone());
            let (Some(a), Some(b)) = (find(&t.nets.0), find(&t.nets.1)) else { continue };
            if !is_pair(&a, &b) {
                let text = "Differential pairs whose nets KiCad does not take for one, as their names have to end in P and N or + and -";
                self.report.item(Level::Lost, text, format!("{a}, {b}"));
            }
            for (n, width, gap) in &t.layers {
                let (width, gap) = (length(*width), length(*gap));
                let Some(layer) = (match n {
                    0 => Some(RuleLayer::All),
                    n => self.layers.copper(*n).map(RuleLayer::One),
                }) else {
                    continue;
                };
                if gap <= 0 {
                    continue;
                }
                out.push(Rule {
                    name: match n {
                        0 => format!("Pair {a}, {b}"),
                        n => format!("Pair {a}, {b} on {}", self.board_layer(*n)),
                    },
                    condition: format!("A.NetName == {} && B.NetName == {}", quoted(&a), quoted(&b)),
                    layer,
                    constraints: vec![Constraint::min("clearance", gap)],
                    ..Rule::default()
                });
                if *n != 0 {
                    continue;
                }
                // Both nets can have the same class if they had none, or one for each alone.
                let alone = |c: &NetClass, net: &str| c.nets == [net.to_owned()] && c.name == net;
                let own = classes.iter().position(|c| alone(c, &a));
                let mut class = own.map_or_else(NetClass::default, |i| classes[i].clone());
                classes.retain(|c| !alone(c, &a) && !alone(c, &b));
                class.name = format!("Pair {a}");
                class.nets = vec![a.clone(), b.clone()];
                class.pair_width = Some(width).filter(|w| *w > 0);
                class.pair_gap = Some(gap);
                classes.push(class);
            }
        }
    }

    /// How far copper stays away from holes that have none.
    fn holes(&mut self, distance: Option<Nm>, out: &mut Vec<Rule>) {
        let Some(v) = distance else { return };
        let mut pads = self.board.footprints.iter().flat_map(|f| &f.pads);
        if !pads.any(|p| p.kind == PadKind::Mechanical) {
            return;
        }
        let bare = "A.Pad_Type == 'NPTH, mechanical'";
        let mut add = |name: &str, condition: String, v: Nm| {
            out.push(Rule {
                name: name.to_owned(),
                condition,
                constraints: vec![Constraint::min("hole_clearance", v)],
                ..Rule::default()
            });
        };
        add("Holes without copper", bare.to_owned(), v);
        if let Some(own) = self.board.closest_own_hole(v) {
            add("Holes in one part", format!("{bare} && {OWN_PADS}"), own);
        }
    }
}
