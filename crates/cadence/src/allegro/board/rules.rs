//! Net classes and rules. Sets of widths and sets of distances have names, and nets, pairs, buses,
//! classes and regions choose one of each. Any of them can also have numbers of its own.

use super::{Converter, code};
use crate::allegro::blocks::{Block, Constraints, Definitions, Key, Spacing, Value};
use crate::allegro::reader::Version::{V172, V175};

use ecad_geom::Nm;
use ecad_import::board::{Layer, LayerSet, PadKind};
use ecad_import::rules::{Constraint, Minimum, RuleLayer};
use ecad_import::{Level, NetClass, Rule, Rules, is_pair};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Groups of nets, from the closest one on.
const GROUPS: [u16; 6] = [0x102, 0x103, 0x104, 0x11e, 0x117, 0x15];
const PAIR: u16 = 0x103;
const MATCHED: u16 = 0x06;
const REGION: u16 = 0x16;

/// For two pads of one part.
const OWN_PADS: &str = "B.Type == 'Pad' && A.Parent == B.Parent";

/// Tracks may be this wide if nobody has set a limit.
const WIDEST: Nm = 20_000_000;

/// So many exceptions show that a check was off.
const MANY: usize = 10;

/// How differently the two programs may measure the length of a net.
const LENGTHS_DIFFER: Nm = 100_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Thing {
    Through,
    Smd,
    Via,
    /// A via that is neither blind nor buried, on boards that have some of those, too.
    OnlyThrough,
    Track,
    Area,
    Blind,
}

use Thing::*;

impl Thing {
    fn condition(self, o: &str) -> String {
        match self {
            Through => format!("{o}.Type == 'Pad' && {o}.Pad_Type == 'Through-hole'"),
            Smd => format!("{o}.Type == 'Pad' && {o}.Pad_Type == 'SMD'"),
            Via => format!("{o}.Type == 'Via'"),
            OnlyThrough => {
                let not = format!("!{o}.isBlindBuriedVia() && !{o}.isMicroVia()");
                format!("{o}.Type == 'Via' && {not}")
            }
            Track => format!("{o}.Type == 'Track'"),
            Area => format!("{o}.Type == 'Zone'"),
            Blind => format!("({o}.isBlindBuriedVia() || {o}.isMicroVia())"),
        }
    }
}

/// Where the distance of two things is in a set, and the first number of properties that change
/// it for one net or region.
const PAIRS: [(Thing, Thing, usize, u16); 21] = [
    (Through, Through, 2, 0x1ce),
    (Through, Smd, 3, 0x1cf),
    (Through, Via, 4, 0x1d0),
    (Through, Track, 5, 0x1d1),
    (Through, Area, 6, 0x1d2),
    (Smd, Smd, 8, 0x1d3),
    (Smd, Via, 9, 0x1d4),
    (Smd, Track, 10, 0x1d5),
    (Smd, Area, 11, 0x1d6),
    (Via, Via, 13, 0x1d7),
    (Via, Track, 14, 0x1d8),
    (Via, Area, 15, 0x1d9),
    (Track, Track, 17, 0x1da),
    (Track, Area, 18, 0x1db),
    (Area, Area, 19, 0x1dc),
    (Blind, Blind, 20, 0x1dd),
    (Through, Blind, 21, 0x1de),
    (Smd, Blind, 22, 0x1df),
    (Via, Blind, 23, 0x1e0),
    (Track, Blind, 24, 0x1e1),
    (Area, Blind, 25, 0x1e2),
];

/// Holes without copper, against pads with holes, SMD pads, vias, tracks and areas.
const HOLES: std::ops::Range<usize> = 44..49;
const HOLE_TO_HOLE: usize = 49;

/// Properties with widths and lengths.
const NARROWEST: u16 = 0x55;
const NECK: u16 = 0x5c;
const WIDEST_TRACK: u16 = 0x173;
const PHASE: u16 = 0x6f;
const DELAY: u16 = 0x11e;
const PHYSICAL_SET: u16 = 0x1a0;
const SPACING_SET: u16 = 0x1a1;

/// Which distances hold: a set, and what is changed by itself.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
struct Distances {
    set: Option<usize>,
    own: BTreeMap<usize, Nm>,
}

/// The same for widths.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
struct Widths {
    set: Option<usize>,
    min: Option<Nm>,
    neck: Option<Nm>,
    max: Option<Nm>,
}

/// The sets of a file, with their names.
struct Sets<'a> {
    old: usize,
    unit: &'a dyn Fn(i32) -> Nm,
    layers: Vec<Layer>,
    widths: Vec<(Key, String, &'a Constraints)>,
    distances: Vec<(Key, String, &'a Spacing)>,
    holes_apart: usize,
}

/// What a width is at least, at most, usually, and what the gap in a pair is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct Width {
    min: Nm,
    usual: Nm,
    max: Option<Nm>,
    gap: Nm,
    /// Where a pair is narrower than elsewhere.
    tight: Nm,
}

impl Sets<'_> {
    fn distance(&self, by: &Distances, at: usize, layer: usize) -> Nm {
        if let Some(own) = by.own.get(&at) {
            return *own;
        }
        let set = by.set.map(|i| self.distances[i].2);
        let row = set.and_then(|s| s.layers.get(layer).or(s.layers.last()));
        let at = if at == HOLE_TO_HOLE { self.holes_apart } else { at };
        let value = row.and_then(|r| r.get(at.checked_sub(self.old)?)).copied();
        (self.unit)(value.unwrap_or(0)).max(0)
    }

    fn width(&self, by: &Widths, layer: usize) -> Width {
        let set = by.set.map(|i| self.widths[i].2);
        let row = set.and_then(|s| s.layers.get(layer).or(s.layers.last()));
        let get = |at: usize| {
            let value = row.and_then(|r| r.get(at - self.old)).copied().unwrap_or(0);
            (self.unit)(value).max(0)
        };
        let usual = by.min.unwrap_or(get(1));
        let neck = by.neck.unwrap_or(get(2));
        let min = if neck > 0 { neck.min(usual) } else { usual };
        let max = Some(by.max.unwrap_or(get(5))).filter(|v| (1..WIDEST).contains(v));
        // The gap may be a little less than it should be.
        let gap = get(7);
        let least = [gap - get(12), get(8), get(10)].into_iter().filter(|v| *v > 0);
        Width { min, usual, max: max.filter(|m| *m >= usual), gap, tight: least.min().unwrap_or(0) }
    }

    /// One value for each group of layers that has the same.
    fn by_layer<T: PartialEq + Copy>(
        &self,
        used: &[usize],
        get: impl Fn(usize) -> T,
    ) -> Vec<(RuleLayer, T)> {
        let all: Vec<(usize, T)> = used.iter().map(|i| (*i, get(*i))).collect();
        let last = self.layers.len() - 1;
        let is_outer = |i: usize| i == 0 || i == last;
        let one = |outer: bool| -> Option<Option<T>> {
            let mut own = all.iter().filter(|(i, _)| is_outer(*i) == outer).map(|(_, v)| *v);
            let first = own.next();
            own.all(|v| Some(v) == first).then_some(first)
        };
        match (one(true), one(false)) {
            (Some(Some(a)), Some(Some(b))) if a == b => vec![(RuleLayer::All, a)],
            (Some(a), Some(b)) => {
                let some = [(RuleLayer::Outer, a), (RuleLayer::Inner, b)];
                let mut some: Vec<_> =
                    some.into_iter().filter_map(|(l, v)| Some((l, v?))).collect();
                if let [(only, _)] = &mut some[..] {
                    *only = RuleLayer::All;
                }
                some
            }
            _ => all.into_iter().map(|(i, v)| (RuleLayer::One(self.layers[i]), v)).collect(),
        }
    }
}

fn quoted(name: &str) -> String {
    format!("'{}'", name.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn millimetres(v: Nm) -> String {
    format!("{} mm", ecad_geom::format_mm(v))
}

/// Which of the nets something counts for.
struct Who {
    name: String,
    /// For `A` and for `B`.
    of: [String; 2],
}

impl Who {
    fn classes(name: &str, classes: &[String]) -> Who {
        let of = ["A", "B"].map(|o| {
            let one = |c: &String| match c.as_str() {
                "Default" => format!("{o}.hasExactNetclass('Default')"),
                c => format!("{o}.hasNetclass({})", quoted(c)),
            };
            classes.iter().map(one).collect::<Vec<_>>().join(" || ")
        });
        Who { name: name.to_owned(), of }
    }

    fn region(name: &str) -> Who {
        let of = ["A", "B"].map(|o| format!("{o}.intersectsArea({})", quoted(name)));
        Who { name: name.to_owned(), of }
    }

    fn one(&self) -> String {
        self.of[0].clone()
    }

    fn either(&self) -> String {
        format!("({} || {})", self.of[0], self.of[1])
    }
}

impl<'a> Converter<'a> {
    fn sets<'b>(&self, unit: &'b dyn Fn(i32) -> Nm) -> Sets<'b>
    where
        'a: 'b,
    {
        let file = self.file;
        let version = file.head.version;
        let mut sets = Sets {
            old: usize::from(version < V172),
            unit,
            layers: (0..self.layers.copper_len()).filter_map(|i| self.layers.copper(i)).collect(),
            widths: Vec::new(),
            distances: Vec::new(),
            holes_apart: if version >= V175 { 75 } else { HOLE_TO_HOLE },
        };
        for (key, b) in file.chain(file.head.constraints) {
            match b {
                Block::Constraints(c) => {
                    let name = self.set_name(c.name, c.fields, key);
                    sets.widths.push((c.name, name, c.as_ref()));
                }
                // Distances of copper to other copper of its own net are not checked by us.
                Block::Spacing(s) if !s.same_net => {
                    sets.distances.push((s.name, self.set_name(s.name, s.fields, key), s));
                }
                _ => {}
            }
        }
        sets
    }

    fn set_name(&self, name: Key, fields: Key, owner: Key) -> String {
        let own = self.file.string(name).trim();
        if !own.is_empty() {
            return own.to_owned();
        }
        // Old files keep the names in a table.
        if name >> 24 == 3 {
            for b in &self.file.blocks {
                if let Block::Definitions(_, Definitions::Names(all)) = b
                    && let Some(own) = all.get((name & 0xff_ffff) as usize)
                    && !own.trim().is_empty()
                {
                    return own.trim().to_owned();
                }
            }
        }
        match self.file.field(fields, owner, code::LOGICAL_PATH) {
            Some(Value::Text(t)) => {
                let end = t.rsplit(":\\").next().unwrap_or(t);
                end.trim_matches('\\').to_owned()
            }
            _ => String::new(),
        }
    }

    /// What the fields of a net, a group or a region say about distances and widths.
    fn said(&self, sets: &Sets, fields: Key, owner: Key) -> (Distances, Widths) {
        let (mut distances, mut widths) = (Distances::default(), Widths::default());
        let length = |v: &Value| match v {
            Value::Number(n) => Some((sets.unit)(*n as i32).max(0)),
            _ => None,
        };
        for f in self.file.fields(fields, owner) {
            let is = |key: Key, name: &str| match &f.value {
                Value::Number(n) => *n == key,
                Value::Text(t) => t.eq_ignore_ascii_case(name),
                _ => false,
            };
            match f.code {
                PHYSICAL_SET => widths.set = sets.widths.iter().position(|(k, n, _)| is(*k, n)),
                SPACING_SET => {
                    distances.set = sets.distances.iter().position(|(k, n, _)| is(*k, n));
                }
                NARROWEST => widths.min = length(&f.value).filter(|v| *v > 0),
                NECK => widths.neck = length(&f.value).filter(|v| *v > 0),
                WIDEST_TRACK => widths.max = length(&f.value).filter(|v| *v > 0),
                code => {
                    if let Some(p) = PAIRS.iter().find(|p| p.3 == code)
                        && let Some(v) = length(&f.value)
                    {
                        distances.own.insert(p.2, v);
                    }
                }
            }
        }
        (distances, widths)
    }

    pub fn rules(&mut self) -> Rules {
        let file = self.file;
        // In metric boards, those who think in mils draw 0.05 mm where the rule says 2 mil.
        let is_metric = file.length(1_000.into()) % 127 != 0;
        let rounded = std::cell::Cell::new(false);
        let unit = |n: i32| {
            let v = file.length(n.into());
            if !is_metric || v <= 0 || v % 12_700 != 0 || v % 5_000 == 0 {
                return v;
            }
            rounded.set(true);
            v / 12_700 * 12_500
        };
        let sets = self.sets(&unit);
        let mut out = Rules { flat_lengths: true, ..Rules::default() };
        if sets.layers.is_empty() {
            return out;
        }
        let is_default = |name: &str| name.eq_ignore_ascii_case("default");
        let usual = (
            Distances {
                set: sets.distances.iter().position(|(_, n, _)| is_default(n)).or({
                    // The first name is the usual one, whatever it is called.
                    let least = (0..sets.distances.len()).min_by_key(|i| sets.distances[*i].0);
                    least
                }),
                own: BTreeMap::new(),
            },
            Widths {
                set: sets.widths.iter().position(|(_, n, _)| is_default(n)).or({
                    let least = (0..sets.widths.len()).min_by_key(|i| sets.widths[*i].0);
                    least
                }),
                ..Widths::default()
            },
        );

        // Nets by what counts for them.
        let mut nets: BTreeMap<(Distances, Widths), BTreeSet<String>> = BTreeMap::new();
        let mut pairs: BTreeMap<Key, Vec<String>> = BTreeMap::new();
        let mut lengths: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut phases: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut matched: BTreeSet<Key> = BTreeSet::new();
        for (key, b) in file.chain(file.head.nets) {
            let Block::Net(n) = b else { continue };
            let name = file.string(n.name).trim().to_owned();
            if name.is_empty() {
                continue;
            }
            // All groups around it, those of groups as well.
            let (mut own, mut at) = (vec![key], 0);
            while let Some(k) = own.get(at).copied() {
                at += 1;
                for g in self.groups.get(&k).into_iter().flatten() {
                    if !own.contains(g) && own.len() < 64 {
                        own.push(*g);
                    }
                }
            }
            let kind = |k: &Key| match file.get(*k) {
                Some(Block::Table(t)) => Some((t.kind, t.fields)),
                _ => None,
            };
            let mut around: Vec<(usize, Key, Key)> = vec![(0, key, n.fields)];
            for k in &own[1..] {
                let Some((kind, fields)) = kind(k) else { continue };
                if kind == PAIR {
                    pairs.entry(*k).or_default().push(name.clone());
                } else if kind == MATCHED {
                    matched.insert(*k);
                }
                if let Some(rank) = GROUPS.iter().position(|g| *g == kind) {
                    around.push((rank + 1, *k, fields));
                }
            }
            around.sort_by_key(|a| a.0);
            let (mut distances, mut widths) = (Distances::default(), Widths::default());
            for (_, k, fields) in &around {
                let (d, w) = self.said(&sets, *fields, *k);
                distances.set = distances.set.or(d.set);
                for (at, v) in d.own {
                    distances.own.entry(at).or_insert(v);
                }
                widths.set = widths.set.or(w.set);
                widths.min = widths.min.or(w.min);
                widths.neck = widths.neck.or(w.neck);
                widths.max = widths.max.or(w.max);
            }
            distances.set = distances.set.or(usual.0.set);
            widths.set = widths.set.or(usual.1.set);
            let text = |code: u16| {
                around.iter().find_map(|(_, k, fields)| match file.field(*fields, *k, code)? {
                    Value::Text(t) => Some(t.clone()),
                    _ => None,
                })
            };
            if let Some(t) = text(DELAY) {
                lengths.entry(t).or_default().insert(name.clone());
            }
            if let Some(t) = text(PHASE) {
                phases.entry(t).or_default().insert(name.clone());
            }
            nets.entry((distances, widths)).or_default().insert(name);
        }

        // Each combination becomes a class.
        let mut names: HashSet<String> = HashSet::from(["default".to_owned()]);
        let mut by_distances: BTreeMap<Distances, Vec<String>> = BTreeMap::new();
        let mut by_widths: BTreeMap<Widths, Vec<String>> = BTreeMap::new();
        let used: Vec<usize> = (0..sets.layers.len()).collect();
        // Nobody sets widths for planes.
        let on: HashSet<Layer> = self.board.tracks.iter().map(|t| t.layer).collect();
        let has_tracks = |i: &usize| !self.layers.is_plane(*i) || on.contains(&sets.layers[*i]);
        let tracked: Vec<usize> = used.iter().copied().filter(has_tracks).collect();
        let tracked = if tracked.is_empty() { used.clone() } else { tracked };
        nets.entry(usual.clone()).or_default();
        let mut all: Vec<_> = nets.into_iter().collect();
        all.sort_by_key(|(key, _)| *key != usual);
        let base: HashMap<Distances, Nm> =
            all.iter().map(|((d, _), _)| (d.clone(), self.base(&sets, d, &used))).collect();
        for ((distances, widths), own) in all {
            let is_usual = (&distances, &widths) == (&usual.0, &usual.1);
            let name = if is_usual {
                "Default".to_owned()
            } else {
                class_name(&sets, &usual, &distances, &widths, &mut names)
            };
            let width = sets.width(&widths, 0);
            let some = |v: Nm| Some(v).filter(|v| *v > 0);
            out.classes.push(NetClass {
                name: name.clone(),
                clearance: Some(base[&distances]),
                track_width: some(width.usual),
                pair_width: some(width.usual).filter(|_| width.gap > 0),
                pair_gap: some(width.gap),
                nets: if is_usual { Vec::new() } else { own.into_iter().collect() },
                ..NetClass::default()
            });
            by_distances.entry(distances).or_default().push(name.clone());
            by_widths.entry(widths).or_default().push(name);
        }

        let mut lowest = Lowest::default();
        for (by, classes) in &by_widths {
            let title = by.set.map_or("", |i| &sets.widths[i].1);
            let who = Who::classes(if title.is_empty() { &classes[0] } else { title }, classes);
            let own: Vec<&NetClass> =
                out.classes.iter().filter(|c| classes.contains(&c.name)).collect();
            let is_default = own.iter().any(|c| c.name == "Default");
            let nets: HashSet<&str> =
                own.iter().flat_map(|c| &c.nets).map(String::as_str).collect();
            let others: HashSet<&str> =
                out.classes.iter().flat_map(|c| &c.nets).map(String::as_str).collect();
            let is_own = |t: &&ecad_import::board::Track| {
                let net = self.board.nets[t.net].as_str();
                nets.contains(net) || is_default && !others.contains(net)
            };
            let tracks: Vec<(Layer, Nm)> =
                self.board.tracks.iter().filter(is_own).map(|t| (t.layer, t.width)).collect();
            let first = out.custom.len();
            width_rules(&sets, by, &tracked, &who, Some(&tracks), &mut out.custom, &mut lowest);
            for r in out.custom[first..].iter().filter(|r| !r.comments.is_empty()) {
                let text =
                    "Many tracks are thinner than the rule for their nets, so it now allows them";
                self.report.item(Level::Changed, text, r.name.as_str());
            }
        }
        self.distance_rules(&sets, &by_distances, &base, &used, &mut out.custom, &mut lowest);
        self.pair_rules(&sets, &pairs, &by_widths, &out.classes, &mut out.custom);
        self.length_rules(&lengths, &phases, &mut out.custom);
        for key in matched {
            if let Some(Block::Table(t)) = file.get(key) {
                let text = "Groups of nets that were to have the same length. Please tell the lengths again";
                self.report.item(Level::Lost, text, file.string(t.name));
            }
        }
        self.region_rules(&sets, &usual, [&used, &tracked], &mut out.custom, &mut lowest);
        self.own_pads(&mut out.custom, &sets, &usual.0, &used);
        let holes: Vec<Nm> =
            used.iter().flat_map(|l| HOLES.map(|at| sets.distance(&usual.0, at, *l))).collect();
        if rounded.get() {
            let text = "This board is metric but some of its rules are in mils. They now count 1 mil as 0.025 mm, as the tracks do";
            self.report.add(Level::Info, text);
        }
        let hole = holes.iter().copied().min().unwrap_or(0);
        // Less than a hundredth of a millimetre is rounding.
        let edge = self.edge_clearance() / 10_000 * 10_000;
        let mut apart = sets.distance(&usual.0, HOLE_TO_HOLE, 0);
        let (many, least) = self.board.close_holes(apart);
        if many >= MANY {
            let text =
                "Many holes are closer to each other than the rule says, so it now allows them";
            let what = format!("{} instead of {}", millimetres(least), millimetres(apart));
            self.report.item(Level::Changed, text, what);
            apart = least;
        }
        out.minimum = Minimum {
            clearance: Some(lowest.clearance.unwrap_or(0)),
            track_width: Some(lowest.width.unwrap_or(0)),
            hole_to_hole: Some(apart),
            hole_clearance: Some(0),
            edge_clearance: Some(edge),
            ..Minimum::default()
        };
        let mut add = |name: &str, condition: &str, layer: RuleLayer, constraint: Constraint| {
            out.custom.push(Rule {
                name: name.to_owned(),
                condition: condition.to_owned(),
                layer,
                constraints: vec![constraint],
                ..Rule::default()
            });
        };
        // Where a pad has no copper, its hole has to stay away from the others.
        for (at, what) in ["Pad' && A.Pad_Type == 'Through-hole'", "Via'"].iter().enumerate() {
            let last = sets.layers.len() - 1;
            let inner = used.iter().filter(|l| (1..last).contains(*l));
            let own = inner.flat_map(|l| [47, 48].map(|i| sets.distance(&usual.0, i, *l)));
            let least = own.min().filter(|v| *v > 0 && self.layers.leaves_out_pads()[at]);
            if let Some(v) = least {
                let name = ["Holes of pads inside", "Holes of vias inside"][at];
                add(
                    name,
                    &format!("A.Type == '{what}"),
                    RuleLayer::Inner,
                    Constraint::min("hole_clearance", v),
                );
            }
        }
        if hole > 0 && self.has_bare_holes() {
            let bare = "A.Pad_Type == 'NPTH, mechanical'";
            add(
                "Holes without copper",
                bare,
                RuleLayer::All,
                Constraint::min("hole_clearance", hole),
            );
            if let Some(v) = self.board.closest_own_hole(hole) {
                let own = format!("{bare} && {OWN_PADS}");
                add(
                    "Holes in one part",
                    &own,
                    RuleLayer::All,
                    Constraint::min("hole_clearance", v),
                );
            }
        }
        if let Some(v) = self.board.closest_pad_to_edge(edge) {
            add(
                "Pads at the edge",
                "A.Type == 'Pad'",
                RuleLayer::All,
                Constraint::min("edge_clearance", v),
            );
            let text = "Pads are closer to the edge of the board than tracks may be, so they have a rule of their own";
            self.report.item(Level::Info, text, millimetres(v));
        }
        out
    }

    /// Pads of one part are as far apart as its maker wants.
    fn own_pads(&mut self, out: &mut Vec<Rule>, sets: &Sets, usual: &Distances, used: &[usize]) {
        let kinds =
            PAIRS[..6].iter().filter(|p| matches!((p.0, p.1), (Through | Smd, Through | Smd)));
        let all = kinds.flat_map(|p| used.iter().map(|l| sets.distance(usual, p.2, *l)));
        let Some(v) = self.board.closest_own_pads(all.max().unwrap_or(0)) else { return };
        out.push(Rule {
            name: "Pads in one part".to_owned(),
            condition: format!("A.Type == 'Pad' && {OWN_PADS}"),
            constraints: vec![Constraint::min("clearance", v)],
            ..Rule::default()
        });
        let text = "Pads of the same part are closer to each other than others may be, so they have a rule of their own";
        self.report.item(Level::Info, text, millimetres(v));
    }

    fn has_bare_holes(&self) -> bool {
        let mut pads = self.board.footprints.iter().flat_map(|f| &f.pads);
        pads.any(|p| p.kind == PadKind::Mechanical)
    }

    /// Pairs of things that can be on this board.
    fn kinds(&self) -> Vec<(Thing, Thing, usize)> {
        let through = LayerSet::of(&[Layer::F_CU, Layer::B_CU]);
        let is_blind =
            |v: &ecad_import::board::Via| !(through.contains(v.top) && through.contains(v.bottom));
        let blind = self.board.vias.iter().any(is_blind);
        let pairs = PAIRS.iter().filter(|p| blind || (p.0 != Blind && p.1 != Blind));
        let exact = |t: Thing| if t == Via && blind { OnlyThrough } else { t };
        pairs.map(|p| (exact(p.0), exact(p.1), p.2)).collect()
    }

    /// The distance that most things of a set have.
    fn base(&self, sets: &Sets, by: &Distances, used: &[usize]) -> Nm {
        let mut count: BTreeMap<Nm, usize> = BTreeMap::new();
        for (_, _, at) in self.kinds() {
            for l in used {
                *count.entry(sets.distance(by, at, *l)).or_default() += 1;
            }
        }
        count.into_iter().max_by_key(|(v, n)| (*n, *v)).map_or(0, |(v, _)| v)
    }

    fn distance_rules(
        &self,
        sets: &Sets,
        all: &BTreeMap<Distances, Vec<String>>,
        base: &HashMap<Distances, Nm>,
        used: &[usize],
        out: &mut Vec<Rule>,
        lowest: &mut Lowest,
    ) {
        let kinds = self.kinds();
        // Where one set has a rule all need one, as rules are stronger than classes.
        let mut need: BTreeSet<usize> = BTreeSet::new();
        for (by, _) in all {
            for (_, _, at) in &kinds {
                if used.iter().any(|l| sets.distance(by, *at, *l) != base[by]) {
                    need.insert(*at);
                }
            }
            lowest.clearance(base[by]);
        }
        let mut rules: Vec<(Nm, Rule)> = Vec::new();
        for (by, classes) in all {
            let title = by.set.map_or("", |i| &sets.distances[i].1);
            let title = if title.is_empty() || !by.own.is_empty() { &classes[0] } else { title };
            let who = Who::classes(title, classes);
            let own: Vec<_> = kinds.iter().filter(|k| need.contains(&k.2)).copied().collect();
            for (v, rule) in distance_rules(sets, by, &own, used, &who, all.len() == 1) {
                lowest.clearance(v);
                rules.push((v, rule));
            }
        }
        // Between nets of two sets the larger distance counts, so the largest come last.
        rules.sort_by_key(|(v, _)| *v);
        out.extend(rules.into_iter().map(|(_, r)| r));
    }

    /// The tracks of a pair are closer to each other than to all others.
    fn pair_rules(
        &mut self,
        sets: &Sets,
        pairs: &BTreeMap<Key, Vec<String>>,
        by_widths: &BTreeMap<Widths, Vec<String>>,
        classes: &[NetClass],
        out: &mut Vec<Rule>,
    ) {
        let class_of: HashMap<&str, &str> = classes
            .iter()
            .flat_map(|c| c.nets.iter().map(|n| (n.as_str(), c.name.as_str())))
            .collect();
        let mut by_gap: BTreeMap<Nm, Vec<String>> = BTreeMap::new();
        for (key, nets) in pairs {
            let [a, b] = &nets[..] else { continue };
            let title = match self.file.get(*key) {
                Some(Block::Table(t)) => self.file.string(t.name),
                _ => "",
            };
            if !is_pair(a, b) {
                let text = "Differential pairs whose nets KiCad does not take for one, as their names have to end in P and N or + and -";
                self.report.item(Level::Lost, text, format!("{title}: {a}, {b}"));
            }
            let class = class_of.get(a.as_str()).copied().unwrap_or("Default");
            let Some((by, _)) = by_widths.iter().find(|(_, c)| c.iter().any(|c| c == class)) else {
                continue;
            };
            let gaps = (0..sets.layers.len()).map(|l| sets.width(by, l).tight);
            if let Some(gap) = gaps.filter(|v| *v > 0).min() {
                let both = format!("A.NetName == {} && B.NetName == {}", quoted(a), quoted(b));
                by_gap.entry(gap).or_default().push(both);
            }
        }
        for (gap, pairs) in by_gap {
            for (i, some) in pairs.chunks(16).enumerate() {
                let count = if i > 0 { format!(" ({})", i + 1) } else { String::new() };
                out.push(Rule {
                    name: format!("Within pairs {}{count}", millimetres(gap)),
                    condition: format!(
                        "A.Type == 'Track' && B.Type == 'Track' && ({})",
                        some.iter().map(|p| format!("({p})")).collect::<Vec<_>>().join(" || ")
                    ),
                    constraints: vec![Constraint::min("clearance", gap)],
                    ..Rule::default()
                });
            }
        }
    }

    fn length_rules(
        &mut self,
        lengths: &BTreeMap<String, BTreeSet<String>>,
        phases: &BTreeMap<String, BTreeSet<String>>,
        out: &mut Vec<Rule>,
    ) {
        let mut pads: HashMap<&str, usize> = HashMap::new();
        for p in self.board.footprints.iter().flat_map(|f| &f.pads) {
            *pads.entry(self.board.nets[p.net].as_str()).or_default() += 1;
        }
        let names = |nets: &mut dyn Iterator<Item = &String>| {
            nets.map(|n| format!("A.NetName == {}", quoted(n))).collect::<Vec<_>>().join(" || ")
        };
        for (said, nets) in lengths {
            let mut ends = said.split(':').map(length);
            let (min, max) = (ends.next().flatten(), ends.next().flatten());
            if min.is_none() && max.is_none() {
                let text = "Delays that nets may have. Only lengths can be checked";
                nets.iter().for_each(|n| self.report.item(Level::Lost, text, n.as_str()));
                continue;
            }
            // The length of a net with more than two ends is that of all its parts.
            let two = |n: &&String| pads.get(n.as_str()) == Some(&2);
            for n in nets.iter().filter(|n| !two(n)) {
                let text = "Lengths between the pins of nets that have more than two";
                self.report.item(Level::Lost, text, n.as_str());
            }
            let condition = names(&mut nets.iter().filter(two));
            if !condition.is_empty() {
                let min = min.map(|v| (v - LENGTHS_DIFFER).max(0));
                let max = max.map(|v| v.saturating_add(LENGTHS_DIFFER));
                let range = Constraint::range("length", min, None, max);
                out.push(Rule {
                    name: format!("Length {}", said.to_lowercase().replace(':', " to ")),
                    condition,
                    constraints: vec![range],
                    ..Rule::default()
                });
            }
        }
        for (said, nets) in phases {
            let Some(max) = length(said).filter(|v| *v > 0) else { continue };
            let mut skew = Constraint::range("skew", None, None, Some(max));
            skew.words = vec!["(within_diff_pairs)".to_owned()];
            out.push(Rule {
                name: format!("Pairs as long as each other to {}", said.to_lowercase()),
                condition: names(&mut nets.iter()),
                constraints: vec![skew],
                ..Rule::default()
            });
        }
    }

    fn region_rules(
        &mut self,
        sets: &Sets,
        usual: &(Distances, Widths),
        [used, tracked]: [&[usize]; 2],
        out: &mut Vec<Rule>,
        lowest: &mut Lowest,
    ) {
        let file = self.file;
        let present: HashSet<String> = {
            let zones = self.board.zones.iter().filter(|z| z.keepout.is_some());
            zones.map(|z| z.name.clone()).collect()
        };
        for (key, b) in file.all() {
            let Block::Table(t) = b else { continue };
            let name = file.string(t.name);
            if t.kind != REGION || !present.contains(name) {
                continue;
            }
            let (distances, mut widths) = self.said(sets, t.fields, key);
            // Tracks keep the widths of their nets where a region has only the usual set.
            widths.set = widths.set.filter(|i| Some(*i) != usual.1.set);
            let who = Who::region(name);
            if widths != Widths::default() {
                width_rules(sets, &widths, tracked, &who, None, out, lowest);
            }
            // Copper is poured as near as everywhere else, where a region wants it to be farther
            // away.
            let more = |at: usize| {
                let all = |by: &Distances| used.iter().map(|l| sets.distance(by, at, *l)).max();
                all(&distances) > all(&usual.0)
            };
            let kinds = self.kinds();
            let kinds: Vec<_> = kinds
                .into_iter()
                .filter(|k| distances.set.is_some() || distances.own.contains_key(&k.2))
                .filter(|(a, b, at)| ![*a, *b].contains(&Area) || !more(*at))
                .collect();
            let mut rules = distance_rules(sets, &distances, &kinds, used, &who, false);
            rules.sort_by_key(|(v, _)| *v);
            for (v, rule) in rules {
                lowest.clearance(v);
                out.push(rule);
            }
        }
    }

    /// How far the copper has to stay away from the edge, by the area in which tracks may be.
    fn edge_clearance(&self) -> Nm {
        let edge = self.board.edge();
        let far = |p: &ecad_geom::Pt| edge.iter().map(|s| s.distance_to(*p)).min();
        let keepins = self.board.zones.iter().filter(|z| z.name == super::zones::ROUTE_KEEPIN);
        let points = keepins.flat_map(|z| &z.outline).flat_map(|c| c.points());
        points.filter_map(far).min().unwrap_or(0)
    }

    /// The name of the region that an area belongs to.
    pub fn region_name(&self, key: Key) -> Option<String> {
        self.groups.get(&key)?.iter().find_map(|g| match self.file.get(*g) {
            Some(Block::Table(t)) if t.kind == REGION => {
                Some(self.file.string(t.name).to_owned()).filter(|n| !n.is_empty())
            }
            _ => None,
        })
    }
}

/// The least of all limits, which a board has for everything.
#[derive(Default)]
struct Lowest {
    clearance: Option<Nm>,
    width: Option<Nm>,
}

impl Lowest {
    fn clearance(&mut self, v: Nm) {
        self.clearance = Some(self.clearance.map_or(v, |l| l.min(v)));
    }

    fn width(&mut self, v: Nm) {
        self.width = Some(self.width.map_or(v, |l| l.min(v)));
    }
}

fn class_name(
    sets: &Sets,
    usual: &(Distances, Widths),
    distances: &Distances,
    widths: &Widths,
    names: &mut HashSet<String>,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if widths.set != usual.1.set {
        parts.extend(widths.set.map(|i| sets.widths[i].1.clone()));
    }
    if distances.set != usual.0.set {
        parts.extend(distances.set.map(|i| sets.distances[i].1.clone()));
    }
    parts.extend(widths.min.map(|v| format!("width {}", millimetres(v))));
    if parts.is_empty() {
        parts.push(if distances.own.is_empty() { "Width" } else { "Distance" }.to_owned());
    }
    parts.retain(|p| !p.is_empty());
    parts.dedup_by_key(|p| p.to_lowercase());
    // Commas separate classes elsewhere.
    let full = parts.join(" + ").replace(',', " ");
    let numbered = (2..).map(|i| format!("{full} {i}"));
    let mut free = std::iter::once(full.clone()).chain(numbered);
    let name = free.find(|n| !n.is_empty() && names.insert(n.to_lowercase()));
    name.expect("numbers do not end")
}

/// Rules for widths. `tracks` are those of the nets, if the rules are for nets.
fn width_rules(
    sets: &Sets,
    by: &Widths,
    used: &[usize],
    who: &Who,
    tracks: Option<&[(Layer, Nm)]>,
    out: &mut Vec<Rule>,
    lowest: &mut Lowest,
) {
    let ends = [Layer::F_CU, Layer::B_CU];
    for (layer, mut w) in sets.by_layer(used, |l| sets.width(by, l)) {
        let is_here = |l: Layer| match layer {
            RuleLayer::All => true,
            RuleLayer::Outer => ends.contains(&l),
            RuleLayer::Inner => !ends.contains(&l),
            RuleLayer::One(own) => own == l,
        };
        // Where this many are too thin, nobody has checked it.
        let thin = tracks.unwrap_or_default().iter().filter(|t| is_here(t.0) && t.1 < w.min);
        let mut comments = Vec::new();
        if let Some(least) = thin.clone().map(|t| t.1).min().filter(|_| thin.count() >= MANY) {
            comments.push(format!("It was at least {}.", millimetres(w.min)));
            w.min = least;
        }
        if w.min > 0 {
            lowest.width(w.min);
        }
        let some = |v: Nm| Some(v).filter(|v| *v > 0);
        let range = Constraint::range("track_width", some(w.min), some(w.usual), w.max);
        let mut constraints = vec![range];
        if w.gap > 0 {
            constraints.push(Constraint::range("diff_pair_gap", Some(w.tight), Some(w.gap), None));
        }
        if w.min <= 0 && w.usual <= 0 && w.max.is_none() && constraints.len() == 1 {
            continue;
        }
        let place = match layer {
            RuleLayer::All => String::new(),
            RuleLayer::Outer => " outside".to_owned(),
            RuleLayer::Inner => " inside".to_owned(),
            RuleLayer::One(l) => format!(" on {}", l.name()),
        };
        let what = if tracks.is_some() { "width" } else { "width in the region" };
        out.push(Rule {
            name: format!("{}: {what}{place}", who.name),
            condition: who.one(),
            layer,
            constraints,
            comments,
        });
    }
}

/// Rules for those pairs of things, with what they ask for.
fn distance_rules(
    sets: &Sets,
    by: &Distances,
    kinds: &[(Thing, Thing, usize)],
    used: &[usize],
    who: &Who,
    only: bool,
) -> Vec<(Nm, Rule)> {
    // The same distance on the same layers is one rule.
    let mut all: Vec<(Nm, RuleLayer, Vec<(Thing, Thing)>)> = Vec::new();
    for (a, b, at) in kinds {
        for (layer, v) in sets.by_layer(used, |l| sets.distance(by, *at, l)) {
            match all.iter_mut().find(|r| (r.0, r.1) == (v, layer)) {
                Some(r) => r.2.push((*a, *b)),
                None => all.push((v, layer, vec![(*a, *b)])),
            }
        }
    }
    let rule = |(v, layer, things): (Nm, RuleLayer, Vec<(Thing, Thing)>)| {
        let mut parts: Vec<String> = Vec::new();
        if !only {
            parts.push(who.either());
        }
        let is_all = things.len() == PAIRS.len();
        if !is_all {
            let both =
                |(a, b): &(Thing, Thing)| format!("({} && {})", a.condition("A"), b.condition("B"));
            let some: Vec<String> = things.iter().map(both).collect();
            parts.push(if let [one] = &some[..] {
                one.clone()
            } else {
                format!("({})", some.join(" || "))
            });
        }
        let place = match layer {
            RuleLayer::All => String::new(),
            RuleLayer::Outer => " outside".to_owned(),
            RuleLayer::Inner => " inside".to_owned(),
            RuleLayer::One(l) => format!(" on {}", l.name()),
        };
        let rule = Rule {
            name: format!("{}: {}{place}", who.name, millimetres(v)),
            condition: parts.join(" && "),
            layer,
            constraints: vec![Constraint::min("clearance", v)],
            comments: Vec::new(),
        };
        (v, rule)
    };
    all.into_iter().map(rule).collect()
}

/// A length with its unit, such as `15MM`.
fn length(text: &str) -> Option<Nm> {
    let text = text.trim().to_ascii_lowercase();
    let end = text.find(|c: char| c.is_ascii_alphabetic())?;
    let number: f64 = text[..end].trim().parse().ok()?;
    let unit = match text[end..].trim() {
        "mil" | "mils" => 25_400.0,
        "mm" | "millimeter" | "millimeters" => 1e6,
        "um" | "micron" | "microns" => 1e3,
        "cm" => 1e7,
        "in" | "inch" | "inches" => 25_400_000.0,
        _ => return None,
    };
    let length = number * unit;
    (0.0..2e9).contains(&length).then_some(length.round() as Nm)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_with_units() {
        assert_eq!(length("15MM"), Some(15_000_000));
        assert_eq!(length(" 5 MILS"), Some(127_000));
        assert_eq!((length("0.2 ns"), length("5"), length("")), (None, None, None));
    }

    #[test]
    fn places_of_distances() {
        // Every pair of things is there once, and the properties go on without a gap.
        let codes: Vec<u16> = PAIRS.iter().map(|p| p.3).collect();
        assert!(codes.windows(2).all(|w| w[1] == w[0] + 1));
        assert!(PAIRS.windows(2).all(|w| w[1].2 > w[0].2));
    }
}
