//! Design rules. Each has a kind and a name, and nets, classes of nets, regions and copper areas
//! name those that count for them. Of every kind there is one for all the others.

use super::super::archive::Document;
use super::super::row::{Row, number, text};
use super::super::shape::mil;
use crate::board::net_name;
use ecad_geom::Nm;
use ecad_import::board::{Board, Connect};
use ecad_import::rules::{Constraint, Minimum, RuleLayer};
use ecad_import::{Level, NetClass, Report, Rule, Rules};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// What a rule is about: a name for people, and the condition for `A` or `B`.
type Who<'a> = Option<(&'a str, &'a dyn Fn(&str) -> String)>;

/// The kinds by the numbers they have in version 2, from 1 on.
const KINDS: [&str; 11] = [
    "SAFE",
    "OTHER",
    "TRACK",
    "BLIND",
    "RADIUS",
    "PLANE",
    "COPPER",
    "PASTE",
    "SOLDER",
    "DIFFER_ENTAIL",
    "NET_LENGTH",
];

/// Tracks may be this wide if nobody changes it.
const USUAL_WIDEST: f64 = 100.0;

/// How differently the two programs may measure the length of a net.
const LENGTHS_DIFFER: Nm = 100_000;

/// What the table of distances tells apart.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Thing {
    Track = 0,
    Smd = 1,
    Through = 2,
    Via = 5,
    Zone = 7,
    Slot = 8,
    Edge = 11,
    Hole = 12,
}

impl Thing {
    /// Its row in a table with so many of them. Older ones have fewer.
    fn row(self, count: usize) -> Option<usize> {
        let row = match (count, self) {
            (8, Thing::Edge) => 7,
            (8, Thing::Zone | Thing::Hole) => return None,
            (8 | 10, Thing::Slot) => return None,
            (10, Thing::Edge) => 8,
            (10, Thing::Hole) => 9,
            _ => self as usize,
        };
        (row < count).then_some(row)
    }

    fn words(self) -> &'static str {
        match self {
            Thing::Track => "track",
            Thing::Smd => "SMD pad",
            Thing::Through => "pad with a hole",
            Thing::Via => "via",
            Thing::Zone => "copper area",
            Thing::Edge => "edge",
            Thing::Slot | Thing::Hole => "hole",
        }
    }

    /// What KiCad's rules say for it.
    fn condition(self, o: &str) -> String {
        match self {
            Thing::Track => format!("{o}.Type == 'Track'"),
            Thing::Smd => format!("{o}.Type == 'Pad' && {o}.Pad_Type == 'SMD'"),
            Thing::Through => format!("{o}.Type == 'Pad' && {o}.Pad_Type == 'Through-hole'"),
            Thing::Via => format!("{o}.Type == 'Via'"),
            Thing::Zone => format!("{o}.Type == 'Zone'"),
            Thing::Edge | Thing::Slot | Thing::Hole => {
                format!("{o}.Pad_Type == 'NPTH, mechanical'")
            }
        }
    }
}

/// The least distances between things.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Safe(Vec<Vec<f64>>);

impl Safe {
    fn read(v: &Value) -> Option<Safe> {
        let row = |v: &Value| -> Option<Vec<f64>> { v.as_array()?.iter().map(number).collect() };
        if let Value::Array(all) = v
            && let Some(rows) = all.iter().map(row).collect::<Option<Vec<_>>>()
            && rows.iter().any(|r| !r.is_empty())
        {
            return Some(Safe(rows));
        }
        children(v).find_map(Safe::read)
    }

    pub fn get(&self, a: Thing, b: Thing) -> Option<Nm> {
        let count = self.0.len();
        let (a, b) = (a.row(count)?, b.row(count)?);
        self.0.get(a.max(b))?.get(a.min(b)).map(|v| mil(*v).max(0))
    }

    fn base(&self) -> Option<Nm> {
        self.get(Thing::Track, Thing::Track)
    }

    /// Pairs of things that have another distance than tracks.
    fn others(&self) -> Vec<(Thing, Thing, Nm)> {
        const ALL: [Thing; 4] = [Thing::Track, Thing::Smd, Thing::Through, Thing::Via];
        let mut out = Vec::new();
        for (i, a) in ALL.iter().enumerate() {
            for b in &ALL[i..] {
                out.extend(
                    self.get(*a, *b).filter(|v| Some(*v) != self.base()).map(|v| (*a, *b, v)),
                );
            }
        }
        out
    }
}

fn children(v: &Value) -> Box<dyn Iterator<Item = &Value> + '_> {
    match v {
        Value::Array(all) => Box::new(all.iter()),
        Value::Object(all) => Box::new(all.values()),
        _ => Box::new(std::iter::empty()),
    }
}

/// The first number with this name, however deep it is.
fn named(v: &Value, name: &str) -> Option<f64> {
    v.get(name).and_then(number).or_else(|| children(v).find_map(|c| named(c, name)))
}

/// The first list with several numbers, and only those.
fn numbers(v: &Value) -> Vec<f64> {
    let own: Vec<f64> = match v {
        Value::Array(all) => all.iter().filter(|v| v.is_number()).filter_map(number).collect(),
        _ => Vec::new(),
    };
    if own.len() > 1 {
        return own;
    }
    children(v).map(numbers).find(|n| !n.is_empty()).unwrap_or(own)
}

struct Entry<'a> {
    kind: &'static str,
    name: String,
    is_default: bool,
    said: &'a Value,
}

impl Entry<'_> {
    /// A number by its name in version 3, or its place in version 2.
    fn get(&self, name: &str, at: usize) -> Option<f64> {
        match self.said {
            Value::Object(_) => named(self.said, name),
            _ => numbers(self.said).get(at).copied(),
        }
    }

    fn length(&self, name: &str, at: usize) -> Option<Nm> {
        self.get(name, at).map(mil)
    }
}

/// Which rules something has.
struct Selector {
    what: String,
    name: String,
    /// Kinds with the names of rules.
    rules: Vec<(&'static str, String)>,
}

/// All rules of a board.
#[derive(Default)]
pub struct Book<'a> {
    rules: Vec<Entry<'a>>,
    selectors: Vec<Selector>,
    /// Nets with what is said about them.
    nets: Vec<&'a Row>,
}

/// How a copper area is poured.
#[derive(Clone, Copy, Debug)]
pub struct Pouring {
    pub clearance: Option<Nm>,
    pub connect: Connect,
    pub spoke: Nm,
    pub gap: Nm,
}

/// How far the openings of the solder mask or the paste reach over pads and vias. `None` if there
/// is no opening.
#[derive(Clone, Copy, Debug, Default)]
pub struct Openings {
    pub mask: Nm,
    pub paste: Nm,
    pub vias: (Option<Nm>, Option<Nm>),
}

fn kind(word: &str) -> Option<&'static str> {
    if let Ok(n) = word.parse::<usize>() {
        return KINDS.get(n.checked_sub(1)?).copied();
    }
    KINDS.into_iter().find(|k| *k == word)
}

/// No opening is this much smaller than its pad.
pub const COVERED: f64 = -500.0;

impl<'a> Book<'a> {
    pub fn read(doc: &'a Document) -> Book<'a> {
        let mut out = Book { nets: doc.all("NET").collect(), ..Book::default() };
        for r in doc.all("RULE") {
            let Some(kind) = kind(&r.text("ruleType")) else { continue };
            let Some(said) = r.get("context").or(r.get("ruleContext")) else { continue };
            out.rules.push(Entry {
                kind,
                name: r.text("name").into_owned(),
                is_default: r.yes("default") || r.text("ruleState") == "DEFAULT",
                said,
            });
        }
        for r in doc.all("RULE_SELECTOR") {
            let [what, name, ..] = r.list("selector") else { continue };
            let rules = r.get("rules").or(r.get("ruleKeyValue")).and_then(Value::as_object);
            let rules = rules.into_iter().flatten();
            let rules = rules.filter_map(|(k, v)| Some((kind(k)?, text(v).into_owned())));
            out.selectors.push(Selector {
                what: text(what).into_owned(),
                name: text(name).into_owned(),
                rules: rules.collect(),
            });
        }
        out
    }

    fn usual(&self, kind: &str) -> Option<&Entry<'a>> {
        self.rules.iter().find(|r| r.kind == kind && r.is_default)
    }

    fn named(&self, kind: &str, name: &str) -> Option<&Entry<'a>> {
        self.rules.iter().find(|r| r.kind == kind && r.name == name)
    }

    /// The rule of a kind that something names. `None` if it has the usual one.
    fn chosen(&self, kind: &str, what: &str, name: &str) -> Option<&Entry<'a>> {
        let own = self.selectors.iter().filter(|s| s.what == what && s.name == name);
        let own = own.flat_map(|s| &s.rules).find(|(k, _)| *k == kind)?;
        self.named(kind, &own.1).filter(|r| !r.is_default)
    }

    /// The same for a net, which can also have it from its class and the like.
    fn of_net(&self, kind: &str, net: &Row) -> Option<&Entry<'a>> {
        let by = [
            ("NET", "name"),
            ("DIFF_PAIR", "differentialName"),
            ("NET_CLASS", "netType"),
            ("EQ_LEN_GRP", "equalLengthGroupName"),
        ];
        by.iter().find_map(|(what, name)| self.chosen(kind, what, &net.text(name)))
    }

    pub fn openings(&self) -> Openings {
        let mask = self.usual("SOLDER");
        let get = |name: &str, at: usize| mask.and_then(|r| r.get(name, at));
        let open = |v: Option<f64>| v.filter(|v| *v > COVERED).map(mil);
        let paste = self.usual("PASTE").and_then(|r| r.get("padTopExpan", 0));
        Openings {
            mask: open(get("padTopExpan", 0)).unwrap_or(0),
            paste: open(paste).unwrap_or(0),
            vias: (open(get("viaTopExpan", 2)), open(get("viaBotExpan", 3))),
        }
    }

    /// The layers of a kind of via that does not go through the whole board.
    pub fn blind(&self, name: &str) -> Option<(i64, i64)> {
        let is_copper = |n: &i64| matches!(n, 1 | 2 | 15..=46);
        fn find(v: &Value, name: &str) -> Vec<i64> {
            if children(v).any(|c| c.as_str().is_some_and(|s| s.trim() == name)) {
                return children(v).filter_map(Value::as_i64).collect();
            }
            children(v).map(|c| find(c, name)).find(|n| !n.is_empty()).unwrap_or_default()
        }
        let all = self.rules.iter().filter(|r| r.kind == "BLIND");
        let layers = all.map(|r| find(r.said, name)).find(|n| !n.is_empty())?;
        let mut layers = layers.into_iter().filter(is_copper);
        Some((layers.next()?, layers.next()?))
    }

    /// The distances that a rule for copper areas asks for, from tracks and from the edge.
    fn apart(&self, rule: &Entry) -> [Option<Nm>; 2] {
        if let Value::Array(all) = rule.said {
            return [1, 2].map(|i| all.get(i).and_then(number).map(mil));
        }
        // In version 3 the distances of copper areas are in a table of their own.
        let own = self.named("SAFE", &format!("Copper_{}", rule.name));
        let own = own.and_then(|r| Safe::read(r.said));
        let own = own.or_else(|| Safe::read(self.usual("SAFE")?.said));
        [Thing::Track, Thing::Edge].map(|t| own.as_ref()?.get(Thing::Zone, t))
    }

    /// How a copper area is poured, by its id and its net.
    pub fn pouring(&self, id: &str, net: &str, report: &mut Report) -> Pouring {
        let row = self.nets.iter().find(|r| r.text("name") == net);
        let rule = self.chosen("COPPER", "POUR", id);
        let rule = rule.or_else(|| self.of_net("COPPER", row?)).or(self.usual("COPPER"));
        let usual = Pouring {
            clearance: None,
            connect: Connect::Thermal,
            spoke: mil(10.0),
            gap: mil(10.0),
        };
        let Some(rule) = rule else { return usual };
        let (single, several);
        if let Value::Array(all) = rule.said {
            let at = |i: usize| all.get(i).and_then(number);
            let style = |i: usize| {
                (connect(&all.get(i).map(text).unwrap_or_default()), at(i + 1), at(i + 2))
            };
            (single, several) = (style(3), style(8));
        } else {
            let style = |name: &str| {
                let own = rule.said.get(name).unwrap_or(&Value::Null);
                let kind = own.pointer("/content/0/connType").map(text).unwrap_or_default();
                (connect(&kind), named(own, "spoWidth"), named(own, "spoSpac"))
            };
            (single, several) = (style("sglPad"), style("mulPad"));
        }
        let join = match (single.0, several.0) {
            (a, b) if a == b => a,
            (Connect::Solid, Connect::Thermal) => Connect::HolesThermal,
            (a, _) => {
                let text = "Copper areas that join pads with holes otherwise than others do it one way now";
                report.item(Level::Changed, text, rule.name.as_str());
                a
            }
        };
        let by = if join == Connect::HolesThermal { several } else { single };
        let length = |v: Option<f64>, usual| v.filter(|v| *v > 0.0).map_or(usual, mil);
        Pouring {
            clearance: self.apart(rule)[0],
            connect: join,
            spoke: length(by.1, usual.spoke),
            gap: length(by.2, usual.gap),
        }
    }
}

/// How pads are joined, by the words of either version.
pub fn connect(word: &str) -> Connect {
    match word {
        "DIRECT" | "1" => Connect::Solid,
        "NONE" | "NO_CONNECT" | "UNCONNECTED" | "2" => Connect::None,
        _ => Connect::Thermal,
    }
}

fn quoted(name: &str) -> String {
    format!("'{}'", name.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// Collects the rules in KiCad's words.
struct Writer {
    out: Rules,
    minimum: Minimum,
}

/// EasyEDA measures distances to a tenth of a mil, and KiCad to half a micrometer.
fn near_enough(distance: Nm) -> Constraint {
    Constraint::min("clearance", (distance - mil(0.05)).max(0))
}

fn lower(limit: &mut Option<Nm>, to: Option<Nm>) {
    if let Some(v) = to {
        *limit = Some(limit.map_or(v, |l| l.min(v)));
    }
}

impl Writer {
    fn rule(&mut self, name: String, condition: String, constraint: Constraint) {
        let layer = RuleLayer::All;
        let constraints = vec![constraint];
        self.out.custom.push(Rule { name, condition, layer, constraints, comments: Vec::new() });
    }

    /// The distances for some things, which `who` tells. Without it, for all of them.
    fn safe(&mut self, safe: &Safe, who: Who) {
        let title = who.map_or(String::new(), |(name, _)| format!("{name}: "));
        lower(&mut self.minimum.clearance, safe.base());
        if let (Some((_, who)), Some(v)) = (who, safe.base()) {
            // Zones have their own distance.
            let condition = format!("{} && A.Type != 'Zone' && B.Type != 'Zone'", who("A"));
            let title = title.trim_end_matches(": ").to_owned();
            self.rule(title, condition, near_enough(v));
        }
        for (a, b, v) in safe.others() {
            lower(&mut self.minimum.clearance, Some(v));
            let both = format!("{} && {}", a.condition("A"), b.condition("B"));
            let condition = match who {
                Some((_, who)) => format!("({} || {}) && {both}", who("A"), who("B")),
                None => both,
            };
            let name = format!("{title}{} to {}", b.words(), a.words());
            self.rule(name, condition, near_enough(v));
        }
    }

    /// How wide tracks may be.
    fn track(&mut self, rule: &Entry, who: Who) {
        let min = rule.length("stroMin", 0);
        lower(&mut self.minimum.track_width, min);
        let max = rule.get("stroMax", 2).filter(|v| *v < USUAL_WIDEST).map(mil);
        let opt = rule.length("stroDef", 1);
        let range = Constraint::range("track_width", min, opt, max);
        match who {
            Some((name, who)) => self.rule(format!("{name}: track width"), who("A"), range),
            None if max.is_some() => self.rule("Track width".into(), String::new(), range),
            None => {}
        }
    }
}

/// The rules of a board. `region` gives the names that regions with rules have now.
pub fn rules(
    book: &Book,
    board: &Board,
    regions: &HashMap<String, String>,
    report: &mut Report,
) -> Rules {
    let out = Rules { flat_lengths: true, ..Rules::default() };
    let mut w = Writer { out, minimum: Minimum::default() };
    let safe = |r: Option<&Entry>| r.and_then(|r| Safe::read(r.said));
    let usual = safe(book.usual("SAFE")).unwrap_or_default();
    let class = |name: &str, by: &dyn Fn(&str) -> Option<usize>| {
        let rule = |kind: &str| by(kind).map(|i| &book.rules[i]);
        let get = |kind: &str, name: &str, at| rule(kind).and_then(|r| r.length(name, at));
        NetClass {
            name: name.to_owned(),
            clearance: safe(rule("SAFE")).and_then(|s| s.base()),
            track_width: get("TRACK", "stroDef", 1),
            via_diameter: get("RADIUS", "defRadius", 1),
            via_hole: get("RADIUS", "defInner", 4),
            pair_width: get("DIFFER_ENTAIL", "stroDef", 1),
            pair_gap: get("DIFFER_ENTAIL", "spacDef", 4),
            ..NetClass::default()
        }
    };
    let place =
        |r: Option<&Entry>| r.and_then(|r| book.rules.iter().position(|o| std::ptr::eq(o, r)));
    w.out.classes.push(class("Default", &|kind| place(book.usual(kind))));
    w.safe(&usual, None);
    if let Some(r) = book.usual("TRACK") {
        w.track(r, None);
    }
    for r in book.rules.iter().filter(|r| r.kind == "RADIUS") {
        lower(&mut w.minimum.via_diameter, r.length("minRadius", 0));
        lower(&mut w.minimum.hole, r.length("minInner", 3));
    }

    // Nets with the same rules, by the name of their class.
    const BY_NET: [&str; 6] = ["SAFE", "TRACK", "RADIUS", "DIFFER_ENTAIL", "NET_LENGTH", "COPPER"];
    let mut groups: BTreeMap<(String, [Option<usize>; 6]), Vec<String>> = BTreeMap::new();
    let apart = book.usual("COPPER").and_then(|r| book.apart(r)[0]);
    let mut near = Vec::new();
    for net in &book.nets {
        let name = net_name(&net.text("name"));
        let own = BY_NET.map(|kind| {
            let rule = book.of_net(kind, net);
            // For copper areas only the distance is of use here.
            place(rule.filter(|r| kind != "COPPER" || book.apart(r)[0] != apart))
        });
        let class = net.text("netType").into_owned();
        if !name.is_empty() && !(class.is_empty() && own.iter().all(Option::is_none)) {
            groups.entry((class, own)).or_default().push(name);
        }
    }
    let mut names: BTreeSet<String> = BTreeSet::from(["default".to_owned()]);
    let mut groups: Vec<_> = groups.into_iter().collect();
    // The largest part of a class keeps its name.
    groups.sort_by_key(|((class, _), nets)| (class.clone(), std::cmp::Reverse(nets.len())));
    for ((class_name, own), nets) in groups {
        let mut by: Vec<&str> =
            own.iter().flatten().map(|i| book.rules[*i].name.as_str()).collect();
        by.dedup();
        let full = [&[class_name.as_str()], &by[..]].concat().join(" ").trim().to_owned();
        let options = [class_name.clone(), full.clone()];
        let numbered = (2..).map(|i| format!("{full} {i}"));
        let mut free = options.into_iter().chain(numbered);
        let name = free.find(|n| !n.is_empty() && names.insert(n.to_lowercase()));
        let name = name.expect("numbers do not end");
        let get = |kind: &str| BY_NET.iter().position(|k| *k == kind).and_then(|i| own[i]);
        w.out.classes.push(NetClass { nets, ..class(&name, &get) });
        let has = |o: &str| format!("{o}.hasNetclass({})", quoted(&name));
        let who = Some((name.as_str(), &has as &dyn Fn(&str) -> String));
        let rule = |kind: &str| get(kind).map(|i| &book.rules[i]);
        if let Some(s) = safe(rule("SAFE")).filter(|s| *s != usual) {
            w.safe(&s, who);
        }
        if let Some(r) = rule("TRACK") {
            w.track(r, who);
        }
        if let Some(v) = rule("COPPER").and_then(|r| book.apart(r)[0]) {
            let condition = format!("(A.Type == 'Zone' || B.Type == 'Zone') && {}", has("A"));
            near.push((format!("{name}: copper areas"), condition, v));
        }
        if let Some(r) = rule("NET_LENGTH") {
            let length = |name, at| r.length(name, at).filter(|v| *v > 0);
            let (min, max) = (length("netLenMin", 0), length("netLenMax", 1));
            let min = min.map(|v| (v - LENGTHS_DIFFER).max(0));
            let max = max.map(|v| v.saturating_add(LENGTHS_DIFFER));
            let range = Constraint::range("length", min, None, max);
            if range.min.is_some() || range.max.is_some() {
                let text = "The lengths that nets may have are 0.1 mm more or less than they were, because KiCad measures the ends of tracks in pads in another way";
                report.item(Level::Changed, text, name.as_str());
                w.rule(format!("{name}: length"), has("A"), range);
            }
        }
    }
    for (id, name) in regions {
        let inside = |o: &str| format!("{o}.intersectsArea({})", quoted(name));
        let who = Some((name.as_str(), &inside as &dyn Fn(&str) -> String));
        if let Some(s) = safe(book.chosen("SAFE", "REGION", id)) {
            w.safe(&s, who);
        }
        if let Some(r) = book.chosen("TRACK", "REGION", id) {
            w.track(r, who);
        }
    }

    // Copper areas have a distance of their own. KiCad would take that of the nets if it is
    // larger, and that of the other area.
    for (name, condition, v) in near {
        w.rule(name, condition, Constraint::min("clearance", v));
    }
    let largest = w.out.classes.iter().filter_map(|c| c.clearance).max();
    let areas = board.zones.iter().filter(|z| !z.teardrop && z.keepout.is_none());
    let mut by_distance: BTreeMap<Nm, BTreeSet<&str>> = BTreeMap::new();
    for z in areas.filter(|z| !z.name.is_empty()) {
        by_distance.entry(z.clearance).or_default().insert(&z.name);
    }
    let largest = largest.max(by_distance.keys().next_back().copied());
    for (v, names) in by_distance.iter().rev() {
        if Some(*v) < largest {
            // Two with the same name cannot be told apart.
            let alone =
                |n: &&&str| by_distance.values().filter(|all| all.contains(*n)).count() == 1;
            let names = names.iter().filter(alone);
            let names: Vec<String> = names.map(|n| format!("A.Name == {}", quoted(n))).collect();
            if !names.is_empty() {
                let condition = format!("A.Type == 'Zone' && ({})", names.join(" || "));
                let name = format!("Copper areas {} mm apart", *v as f64 / 1e6);
                w.rule(name, condition, Constraint::min("clearance", *v));
            }
        }
    }

    // The edge of the board.
    const NEAR_EDGE: [Thing; 5] =
        [Thing::Track, Thing::Smd, Thing::Through, Thing::Via, Thing::Zone];
    let copper = book.rules.iter().filter(|r| r.kind == "COPPER");
    let copper = copper.filter_map(|r| book.apart(r)[1]).min();
    let edges = NEAR_EDGE.map(|t| {
        let own = copper.filter(|_| t == Thing::Zone);
        (t, own.or(usual.get(Thing::Edge, t)))
    });
    let edge = edges.iter().filter_map(|(_, v)| *v).min();
    for (t, v) in edges {
        if let Some(v) = v.filter(|v| Some(*v) != edge) {
            let name = format!("{} to edge", t.words());
            w.rule(name, t.condition("A"), Constraint::min("edge_clearance", v));
        }
    }
    // Holes are drilled or cut out, which looks the same now.
    let holes = [Thing::Hole, Thing::Slot].map(|t| usual.get(t, Thing::Track));
    if let Some(v) = holes.into_iter().flatten().min().filter(|v| *v > 0) {
        let condition = Thing::Hole.condition("A");
        w.rule("Holes without copper".into(), condition, Constraint::min("hole_clearance", v));
    }
    let apart = book.usual("OTHER").and_then(|r| r.length("holeClearance", 99));
    w.out.minimum = Minimum {
        clearance: w.minimum.clearance.or(Some(0)),
        track_width: w.minimum.track_width.or(Some(0)),
        hole_to_hole: apart.or(Some(0)),
        hole_clearance: Some(0),
        edge_clearance: edge.or(Some(0)),
        ..w.minimum
    };
    w.out.minimum.allow_present(board);
    pairs(book, report);
    w.out
}

/// KiCad knows differential pairs by the names of their nets.
fn pairs(book: &Book, report: &mut Report) {
    let mut all: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for net in &book.nets {
        let pair = net.text("differentialName").into_owned();
        if !pair.is_empty() {
            all.entry(pair).or_default().push(net.text("name").into_owned());
        }
    }
    for (pair, nets) in all {
        if let [a, b] = &nets[..]
            && !is_pair(a, b)
        {
            let text = "Differential pairs whose nets KiCad does not take for one, as their names have to end in P and N or + and -";
            report.item(Level::Lost, text, format!("{pair}: {a}, {b}"));
        }
    }
}

fn is_pair(a: &str, b: &str) -> bool {
    let end = |s: &str| {
        let rest = s.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_');
        let sign = rest.chars().next_back()?;
        Some((rest[..rest.len() - sign.len_utf8()].to_owned(), sign, s[rest.len()..].to_owned()))
    };
    let (Some(a), Some(b)) = (end(a), end(b)) else { return false };
    let signs = [a.1, b.1];
    let known = [['P', 'N'], ['N', 'P'], ['+', '-'], ['-', '+']].contains(&signs);
    known && a.0 == b.0 && a.2 == b.2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairs_by_name() {
        assert!(is_pair("USB_P", "USB_N") && is_pair("D-", "D+") && is_pair("CK_P0", "CK_N0"));
        assert!(!is_pair("USB_DP", "USB_DM") && !is_pair("AP", "BN") && !is_pair("", "P"));
    }

    #[test]
    fn tables() {
        let rows = |n: usize| (0..n).map(|i| vec![i as f64; i + 1]).collect::<Vec<_>>();
        let v = |n: usize| serde_json::json!(["mil", rows(n)]);
        let (old, new) = (Safe::read(&v(8)).unwrap(), Safe::read(&v(13)).unwrap());
        assert_eq!(new.get(Thing::Track, Thing::Edge), Some(mil(11.0)));
        assert_eq!(old.get(Thing::Track, Thing::Edge), Some(mil(7.0)));
        assert_eq!((old.get(Thing::Zone, Thing::Via), old.base()), (None, Some(0)));
        assert_eq!(new.others().len(), 9);
    }
}
