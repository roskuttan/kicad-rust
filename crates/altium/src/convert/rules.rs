//! Altium's design rules in KiCad's words.

use crate::document::Document;
use crate::layers::Layers;
use crate::props::Props;
use crate::rules::{Rule, RuleBook, object_gaps};
use crate::scope::{Classes, Condition, Scope};
use ecad_geom::Nm;
use ecad_import::board::{Connect, Layer};
use ecad_import::rules::{Constraint, NetClass, Rule as Ours, RuleLayer, Rules};
use ecad_import::{Level, Report};
use std::collections::BTreeMap;

/// What only matters while Altium's own autorouter works, or what is always checked here.
const SETTINGS: &[&str] = &[
    "FanoutControl",
    "RoutingTopology",
    "RoutingPriority",
    "RoutingCorners",
    "RoutingViaStyle",
    "SMDNeckDown",
    "SMDToCorner",
    "SMDToPlane",
    "SMDEntry",
    "LayerPairs",
    "UnRoutedNet",
    "ModifiedPolygon",
    "UnpouredPolygon",
    "NetAntennae",
    "AcuteAngle",
    "SupplyNets",
    "Testpoint",
    "TestPointUsage",
    "AssemblyTestpoint",
    "AssyTestPointUsage",
    "ViasUnderSMD",
    "MaxViaCount",
    // These are read where they matter.
    "RoomDefinition",
    "PolygonConnect",
    "PlaneConnect",
    "PlaneClearance",
    "SolderMaskExpansion",
    "PasteMaskExpansion",
];

/// What the things that rules speak of are called on our board.
#[derive(Clone, Copy)]
pub struct Called<'a> {
    pub classes: &'a Classes,
    pub layers: &'a Layers,
    /// Our name of a net of the file.
    pub net: &'a dyn Fn(&str) -> String,
    /// Footprints that became several: the name in the file and ours.
    pub variants: &'a [(String, String)],
}

struct Maker<'a> {
    doc: &'a Document,
    book: &'a RuleBook,
    called: Called<'a>,
    report: &'a mut Report,
    out: Rules,
    /// Rules that cannot be said here.
    untold: Vec<Ours>,
}

pub fn design_rules(doc: &Document, book: &RuleBook, called: Called, report: &mut Report) -> Rules {
    let mut m = Maker { doc, book, called, report, out: Rules::default(), untold: Vec::new() };
    m.net_classes();
    m.clearances();
    m.widths();
    m.vias();
    m.holes();
    m.edges_and_silk();
    m.pairs();
    m.lengths();
    m.short_circuits();
    m.layers_to_route();
    m.connections_of_vias();
    m.others();
    let mut custom = std::mem::take(&mut m.untold);
    custom.append(&mut m.out.custom);
    let mut names: Vec<String> = Vec::new();
    for r in &mut custom {
        let mut name = r.name.clone();
        let mut n = 1;
        while names.contains(&name) {
            n += 1;
            name = format!("{} {n}", r.name);
        }
        r.name.clone_from(&name);
        names.push(name);
    }
    m.out.custom = custom;
    m.out
}

/// Names of the members of a class.
fn members(p: &Props) -> Vec<&str> {
    (0..).map_while(|i| p.get(&format!("M{i}"))).collect()
}

/// The limit for the whole board: the least that any of the rules asks for. Nothing if none of
/// them is about everything, as then there are things without a limit.
fn least(rules: &[&Rule], all: impl Iterator<Item = Nm>) -> Option<Nm> {
    let usual = rules.iter().any(|r| r.scopes.iter().all(Scope::is_all));
    Some(if usual { all.min().unwrap_or(0) } else { 0 })
}

impl<'a> Maker<'a> {
    /// The rules of a kind that ever apply, the strongest first. The last one is for everything
    /// if there is one like that.
    fn rules(&self, kind: &'a str) -> Vec<&'a Rule> {
        let mut out = Vec::new();
        for r in self.book.of_kind(kind) {
            out.push(r);
            if r.scopes.iter().all(Scope::is_all) {
                break;
            }
        }
        out
    }

    fn condition(&self, r: &Rule) -> Result<String, String> {
        let layer = |name: &str| self.called.layers.called(name).map(|l| l.name());
        let one = |object: char, s: &Scope| {
            let Called { classes, net, variants, .. } = self.called;
            Condition { object, net, layer: &layer, classes, variants }.of(s).map_err(|e| e.0)
        };
        Ok(both(one('A', &r.scopes[0])?, one('B', &r.scopes[1])?))
    }

    /// Adds rules for those of Altium, which come strongest first. `make` says what each of them
    /// demands: a layer, a condition that comes on top, and the constraints. The strongest comes
    /// first there too.
    fn custom(
        &mut self,
        rules: &[&Rule],
        make: impl Fn(&Maker, &Rule) -> Vec<(RuleLayer, String, Vec<Constraint>)>,
    ) {
        for r in rules.iter().rev() {
            let parts = make(self, r);
            if parts.is_empty() {
                continue;
            }
            match self.condition(r) {
                Ok(condition) => {
                    for (layer, more, constraints) in parts.into_iter().rev() {
                        let condition = both(condition.clone(), more);
                        let name = r.name.clone();
                        self.out.custom.push(Ours {
                            name,
                            condition,
                            layer,
                            constraints,
                            comments: Vec::new(),
                        });
                    }
                }
                Err(word) => self.cannot(r, Some(&word)),
            }
        }
    }

    /// Keeps a rule as a comment and tells about it.
    fn cannot(&mut self, r: &Rule, word: Option<&str>) {
        let text =
            "Design rules that do not exist here. They are kept as comments in the rules file";
        let word = word.map_or(String::new(), |w| format!(" ({w})"));
        let kind =
            if r.name.starts_with(&r.kind) { String::new() } else { format!("{}: ", r.kind) };
        self.report.item(Level::Lost, text, format!("{kind}{}{word}", r.name));
        let settings: Vec<String> = {
            const SHOWN: [&str; 13] = [
                "GAP",
                "MINLIMIT",
                "MAXLIMIT",
                "PREFEREDWIDTH",
                "TOLERANCE",
                "MINHEIGHT",
                "MAXHEIGHT",
                "WIDTH",
                "HOLEWIDTH",
                "MINSOLDERMASKWIDTH",
                "VERTICALGAP",
                "LIMIT",
                "ALLOWED",
            ];
            SHOWN.iter().filter_map(|k| Some(format!("{k} = {}", r.props.get(k)?))).collect()
        };
        let mut comments = vec![format!("{} \"{}\", not checked here", r.kind, r.name)];
        for (q, side) in r.queries.iter().zip(["first", "second"]) {
            if !q.is_empty() && !q.eq_ignore_ascii_case("all") {
                comments.push(format!("  {side} object: {q}"));
            }
        }
        if !settings.is_empty() {
            comments.push(format!("  {}", settings.join(", ")));
        }
        self.out.remarks.push(comments);
    }

    /// The class of the nets a rule is about, if it is about one class and nothing else.
    fn class_of(&self, r: &Rule) -> Option<usize> {
        let Scope::Is(name, class) = &r.scopes[0] else { return None };
        let ours = name == "innetclass" && r.scopes[1].is_all();
        self.out.classes.iter().position(|c| ours && c.name.eq_ignore_ascii_case(class))
    }

    fn net_classes(&mut self) {
        self.out.classes.push(NetClass { name: "Default".to_owned(), ..NetClass::default() });
        for p in &self.doc.classes {
            if p.int("KIND") != Some(0) || p.yes("SUPERCLASS") {
                continue;
            }
            let nets = members(p)
                .into_iter()
                .map(|n| (self.called.net)(n))
                .filter(|n| !n.is_empty())
                .collect();
            self.out.classes.push(NetClass {
                name: p.text("NAME").to_owned(),
                nets,
                ..NetClass::default()
            });
        }
    }

    /// Lets `set` write the sizes of a rule into the class it is about.
    fn put_into_classes(&mut self, rules: &[&Rule], set: impl Fn(&mut NetClass, &Rule)) {
        // The strongest comes last, so that it stays.
        for r in rules.iter().rev() {
            if r.scopes.iter().all(Scope::is_all) {
                set(&mut self.out.classes[0], r);
            } else if let Some(i) = self.class_of(r) {
                set(&mut self.out.classes[i], r);
            }
        }
    }

    fn clearances(&mut self) {
        let mut rules = Vec::new();
        for r in self.rules("Clearance") {
            // Ours are about different nets.
            if r.props.text("NETSCOPE") == "SameNet" {
                self.cannot(r, Some("same net"))
            } else {
                rules.push(r)
            }
        }
        let gap = |r: &Rule| r.props.length("GENERICCLEARANCE").or(r.props.length("GAP"));
        self.out.classes[0].clearance =
            rules.last().filter(|r| r.scopes.iter().all(Scope::is_all)).and_then(|r| gap(r));
        let own = |r: &Rule| object_gaps(r.props.text("OBJECTCLEARANCES"));
        let holes = |r: &Rule| {
            let holes =
                own(r).into_iter().filter(|(a, b, _)| a == "Hole" || b == "Hole").map(|o| o.2);
            holes.max().or(gap(r)).unwrap_or(0)
        };
        let copper = |r: &Rule| {
            own(r).into_iter().filter(|(a, b, _)| a != "Hole" && b != "Hole").map(|o| o.2)
        };
        if !rules.is_empty() {
            self.out.classes[0].clearance.get_or_insert(0);
        }
        self.out.minimum.clearance =
            least(&rules, rules.iter().flat_map(|r| copper(r).chain(gap(r))));
        self.out.minimum.hole_clearance = least(&rules, rules.iter().map(|r| holes(r)));
        for r in rules.iter().filter(|r| finer_than_ours(&own(r))) {
            let text = "Clearances of arcs or fills that differ from those of tracks and other shapes. Here they are the same";
            self.report.item(Level::Changed, text, r.name.as_str());
        }
        let minimum = self.out.minimum.clone();
        self.custom(&rules, |_, r| {
            let usual = r.scopes.iter().all(Scope::is_all);
            let base = gap(r).unwrap_or(0);
            let mut out = Vec::new();
            for (gap, condition) in by_objects(&own(r), base) {
                out.push((RuleLayer::All, condition, vec![Constraint::min("clearance", gap)]));
            }
            let mut general = Vec::new();
            if !usual {
                general.push(Constraint::min("clearance", base));
            }
            if !usual || Some(holes(r)) != minimum.hole_clearance {
                general.push(Constraint::min("hole_clearance", holes(r)));
            }
            if !general.is_empty() {
                out.push((RuleLayer::All, String::new(), general));
            }
            out
        });
    }

    /// Limits that can differ from layer to layer: the general ones, then those of single layers.
    fn by_layer(
        &self,
        p: &Props,
        general: [&str; 3],
        own: [&str; 3],
    ) -> Vec<(RuleLayer, [Option<Nm>; 3])> {
        let general = general.map(|k| p.length(k));
        let count = self.called.layers.copper().len();
        let one = |(l, slot): (Layer, usize)| {
            let name = match slot {
                0 => "TOPLAYER".to_owned(),
                31 => "BOTTOMLAYER".to_owned(),
                n => format!("MIDLAYER{n}"),
            };
            let v = own.map(|k| p.length(&format!("{name}_{k}")));
            let plane = self.called.layers.planes().any(|(_, plane)| plane == l);
            // Only values that differ from the general ones are there.
            let v = [0, 1, 2].map(|i| v[i].or(general[i]));
            (!plane && v.iter().any(Option::is_some)).then_some((l, v))
        };
        let single: Vec<(Layer, [Option<Nm>; 3])> =
            self.called.layers.slots().into_iter().filter_map(one).collect();
        let Some((_, first)) = single.first() else { return vec![(RuleLayer::All, general)] };
        if single.iter().all(|(_, v)| v == first) {
            return vec![(RuleLayer::All, *first)];
        }
        let mut out: Vec<_> = single.iter().map(|(l, v)| (RuleLayer::One(*l), *v)).collect();
        if single.len() < count {
            out.push((RuleLayer::All, general));
        }
        out
    }

    fn widths(&mut self) {
        let rules = self.rules("Width");
        let general = ["MINLIMIT", "PREFEREDWIDTH", "MAXLIMIT"];
        let own = ["MINWIDTH", "PREFWIDTH", "MAXWIDTH"];
        self.put_into_classes(&rules, |c, r| c.track_width = r.props.length("PREFEREDWIDTH"));
        let all = rules.iter().flat_map(|r| self.by_layer(&r.props, general, own));
        let min = least(&rules, all.filter_map(|(_, v)| v[0]));
        self.out.minimum.track_width = min;
        self.custom(&rules, |m, r| {
            let limits = m.by_layer(&r.props, general, own).into_iter();
            limits
                .map(|(l, [min, opt, max])| {
                    (l, String::new(), vec![Constraint::range("track_width", min, opt, max)])
                })
                .collect()
        });
    }

    fn vias(&mut self) {
        let rules = self.rules("RoutingVias");
        self.put_into_classes(&rules, |c, r| {
            (c.via_diameter, c.via_hole) = (r.props.length("WIDTH"), r.props.length("HOLEWIDTH"));
        });
        self.out.minimum.via_diameter =
            least(&rules, rules.iter().filter_map(|r| r.props.length("MINWIDTH")));
        self.custom(&rules, |_, r| {
            let limits = ["MINWIDTH", "WIDTH", "MAXWIDTH"].map(|k| r.props.length(k));
            let holes = ["MINHOLEWIDTH", "HOLEWIDTH", "MAXHOLEWIDTH"].map(|k| r.props.length(k));
            let range =
                |kind, [min, opt, max]: [Option<Nm>; 3]| Constraint::range(kind, min, opt, max);
            let via = "A.Type == 'Via'".to_owned();
            vec![(
                RuleLayer::All,
                via,
                vec![range("via_diameter", limits), range("hole_size", holes)],
            )]
        });
    }

    fn holes(&mut self) {
        let rules = self.rules("HoleSize");
        let mut absolute = Vec::new();
        for r in rules {
            if r.props.get("ABSOLUTEVALUES").is_none_or(|_| r.props.yes("ABSOLUTEVALUES")) {
                absolute.push(r);
            } else {
                self.cannot(r, Some("in percent"));
            }
        }
        let min = |r: &Rule| r.props.length("MINLIMIT");
        let vias = self.book.of_kind("RoutingVias").filter_map(|r| r.props.length("MINHOLEWIDTH"));
        self.out.minimum.hole =
            least(&absolute, absolute.iter().filter_map(|r| min(r)).chain(vias));
        self.custom(&absolute, |_, r| {
            let limits = Constraint::range("hole_size", min(r), None, r.props.length("MAXLIMIT"));
            // Those for vias are stronger, if there are any.
            vec![(RuleLayer::All, "A.Type == 'Pad'".to_owned(), vec![limits])]
        });
        let simple = [
            ("HoleToHoleClearance", "GAP", "hole_to_hole"),
            ("MinimumAnnularRing", "MINIMUMRING", "annular_width"),
        ];
        for (kind, key, ours) in simple {
            let rules = self.rules(kind);
            let min = least(&rules, rules.iter().filter_map(|r| r.props.length(key)));
            if ours == "hole_to_hole" {
                self.out.minimum.hole_to_hole = min
            } else {
                self.out.minimum.annular_ring = min
            }
            self.simple(&rules, key, ours);
        }
    }

    /// Rules with a smallest value and nothing else. The usual one is a setting of the board.
    fn simple(&mut self, rules: &[&Rule], key: &str, ours: &str) {
        if let [only] = rules
            && only.scopes.iter().all(Scope::is_all)
        {
            return;
        }
        self.custom(rules, |_, r| {
            let v = r.props.length(key).unwrap_or(0);
            vec![(RuleLayer::All, String::new(), vec![Constraint::min(ours, v)])]
        });
    }

    /// KiCad asks about the edge and the other thing in both orders, so rules about what is not
    /// somewhere would hold for the edge itself.
    fn edge_clearance(&mut self, rules: &[&Rule]) {
        if let [only] = rules
            && only.scopes.iter().all(Scope::is_all)
        {
            return;
        }
        let flipped: Vec<Rule> = rules
            .iter()
            .map(|r| Rule { scopes: [Scope::All, r.scopes[0].clone()], ..(*r).clone() })
            .collect();
        self.custom(&flipped.iter().collect::<Vec<_>>(), |_, r| {
            let v = r.props.length("GAP").unwrap_or(0);
            let edge = "A.existsOnLayer('Edge.Cuts')".to_owned();
            vec![(RuleLayer::All, edge, vec![Constraint::min("edge_clearance", v)])]
        });
    }

    fn edges_and_silk(&mut self) {
        let edges = self.rules("BoardOutlineClearance");
        self.out.minimum.edge_clearance =
            least(&edges, edges.iter().filter_map(|r| r.props.length("GAP")));
        self.edge_clearance(&edges);
        let mask = self.rules("SilkToSolderMaskClearance");
        let silk = self.rules("SilkToSilkClearance");
        let gaps = mask.iter().filter_map(|r| r.props.length("MINSILKSCREENTOMASKGAP"));
        let gaps = gaps.chain(silk.iter().filter_map(|r| r.props.length("SILKTOSILKCLEARANCE")));
        self.out.minimum.silk_clearance = Some(gaps.min().unwrap_or(0));
        // The usual rule is about pads here.
        let to_pads = |r: &Rule| r.scopes[1].is_all() && r.queries[0].eq_ignore_ascii_case("ispad");
        if mask.len() > 1 || mask.iter().any(|r| !to_pads(r)) {
            self.simple(&mask, "MINSILKSCREENTOMASKGAP", "silk_clearance");
        }
    }

    fn pairs(&mut self) {
        let rules = self.rules("DiffPairsRouting");
        let general = ["MINLIMIT", "MOSTFREQGAP", "MAXLIMIT"];
        let own = ["MINGAP", "PREFGAP", "MAXGAP"];
        let first = |r: &Rule, key: &str| {
            let names = self.called.layers.slots().into_iter().map(|(_, slot)| match slot {
                0 => "TOPLAYER".to_owned(),
                31 => "BOTTOMLAYER".to_owned(),
                n => format!("MIDLAYER{n}"),
            });
            names.filter_map(|n| r.props.length(&format!("{n}_{key}"))).next()
        };
        let sizes: Vec<(Option<Nm>, Option<Nm>)> = rules
            .iter()
            .map(|r| (first(r, "PREFWIDTH"), first(r, "PREFGAP").or(r.props.length("MOSTFREQGAP"))))
            .collect();
        for (r, (width, gap)) in rules.iter().zip(sizes).rev() {
            let class = if r.scopes.iter().all(Scope::is_all) { Some(0) } else { self.class_of(r) };
            if let Some(c) = class {
                (self.out.classes[c].pair_width, self.out.classes[c].pair_gap) = (width, gap);
            }
        }
        // Where the two are further apart, Altium counts them as not coupled, so that there is no
        // largest gap.
        self.custom(&rules, |m, r| {
            let pair = || "A.inDiffPair('*')".to_owned();
            let mut out = Vec::new();
            if let Some(max) = r.props.length("MAXUNCOUPLEDLENGTH") {
                let c = Constraint::range("diff_pair_uncoupled", None, None, Some(max));
                out.push((RuleLayer::All, pair(), vec![c]));
            }
            for (l, [min, opt, _]) in m.by_layer(&r.props, general, own) {
                out.push((l, pair(), vec![Constraint::range("diff_pair_gap", min, opt, None)]));
            }
            // This is what counts for their width too, not the rules for other tracks.
            for (l, [min, opt, max]) in
                m.by_layer(&r.props, [""; 3], ["MINWIDTH", "PREFWIDTH", "MAXWIDTH"])
            {
                if min.or(max).is_some() {
                    out.push((l, pair(), vec![Constraint::range("track_width", min, opt, max)]));
                }
            }
            out
        });
        for (name, p, n) in &self.called.classes.pair_nets {
            let (p, n) = ((self.called.net)(p), (self.called.net)(n));
            if !is_pair(&p, &n) {
                let text = "Differential pairs that are not seen as such here, as their nets do not differ in + and - or P and N";
                self.report.item(Level::Changed, text, format!("{name} ({p}, {n})"));
            }
        }
    }

    fn lengths(&mut self) {
        let rules = self.rules("MatchedLengths");
        self.custom(&rules, |_, r| {
            let max = r.props.length("TOLERANCE");
            let mut out = Vec::new();
            if r.props.yes("CHECKNETSINDIFFPAIR") {
                let mut c = Constraint::range("skew", None, None, max);
                c.words.push("(within_diff_pairs)".to_owned());
                out.push((RuleLayer::All, "A.inDiffPair('*')".to_owned(), vec![c]));
            }
            let others = ["CHECKDIFFPAIRVSDIFFPAIR", "CHECKOTHERS"].iter().any(|k| r.props.yes(k));
            if (others || !r.props.has("CHECKOTHERS")) && !r.scopes[0].is_all() {
                out.push((
                    RuleLayer::All,
                    String::new(),
                    vec![Constraint::range("skew", None, None, max)],
                ));
            }
            out
        });
        let rules = self.rules("Length");
        self.custom(&rules, |_, r| {
            let c = Constraint::range(
                "length",
                r.props.length("MINLIMIT"),
                None,
                r.props.length("MAXLIMIT"),
            );
            vec![(RuleLayer::All, String::new(), vec![c])]
        });
    }

    fn short_circuits(&mut self) {
        for r in self.rules("ShortCircuit") {
            if r.props.yes("ALLOWED") {
                self.cannot(r, Some("allowed"));
            }
        }
    }

    /// Layers on which nothing may be routed.
    fn layers_to_route(&mut self) {
        let rules = self.rules("RoutingLayers");
        self.custom(&rules, |m, r| {
            let closed = |(l, slot): (Layer, usize)| {
                let name = match slot {
                    0 => "TOP LAYER_V5".to_owned(),
                    31 => "BOTTOM LAYER_V5".to_owned(),
                    n => format!("MID LAYER {n}_V5"),
                };
                (r.props.has(&name) && !r.props.yes(&name)).then_some(l)
            };
            let closed = m.called.layers.slots().into_iter().filter_map(closed);
            closed
                .map(|l| {
                    (
                        RuleLayer::One(l),
                        String::new(),
                        vec![Constraint::words("disallow", &["track"])],
                    )
                })
                .collect()
        });
    }

    /// Our zones join vias without spokes if nothing else is said.
    fn connections_of_vias(&mut self) {
        let mut rules = Vec::new();
        for r in self.rules("PolygonConnect") {
            let of_vias = r.props.has("VIA.CONNECTSTYLE");
            let holes_only = |q: &str| q.to_lowercase().contains("isvia");
            if of_vias
                || r.queries.iter().any(|q| holes_only(q))
                || r.scopes.iter().all(Scope::is_all)
            {
                rules.push(r);
            }
        }
        self.custom(&rules, |_, r| {
            let j = r.via_joint();
            let via = "A.Type == 'Via'".to_owned();
            let constraints = match j.connect {
                Connect::Solid | Connect::HolesThermal => {
                    vec![Constraint::words("zone_connection", &["solid"])]
                }
                Connect::None => vec![Constraint::words("zone_connection", &["none"])],
                Connect::Thermal => vec![
                    Constraint::words("zone_connection", &["thermal_reliefs"]),
                    Constraint::min("thermal_relief_gap", j.gap),
                    Constraint::range("thermal_spoke_width", None, Some(j.spoke), None),
                ],
            };
            vec![(RuleLayer::All, via, constraints)]
        });
    }

    fn others(&mut self) {
        const TOLD: [&str; 14] = [
            "Clearance",
            "Width",
            "RoutingVias",
            "HoleSize",
            "HoleToHoleClearance",
            "MinimumAnnularRing",
            "BoardOutlineClearance",
            "SilkToSolderMaskClearance",
            "SilkToSilkClearance",
            "DiffPairsRouting",
            "MatchedLengths",
            "Length",
            "ShortCircuit",
            "RoutingLayers",
        ];
        for r in self.book.all.iter().filter(|r| r.enabled) {
            let kind = r.kind.as_str();
            if !TOLD.contains(&kind) && !SETTINGS.contains(&kind) {
                self.cannot(r, None);
            }
        }
    }
}

fn both(a: String, b: String) -> String {
    match (a.is_empty(), b.is_empty()) {
        (true, _) => b,
        (_, true) => a,
        _ if a == b => a,
        _ => format!("{a} && {b}"),
    }
}

/// Distances of a clearance rule for certain kinds of things, each with the condition for it.
fn by_objects(gaps: &[(String, String, Nm)], base: Nm) -> Vec<(Nm, String)> {
    const KINDS: [&str; 6] = ["Track", "SMDPad", "THPad", "Via", "Graphic", "Zone"];
    // What Altium calls them. Arcs count as tracks for us, and fills as regions.
    let theirs = |k: &'static str| match k {
        "Graphic" => "Region",
        "Zone" => "Poly",
        k => k,
    };
    // Only distances that differ from the usual one are listed.
    let gap = |a: &str, b: &str| {
        let found = gaps.iter().find(|(x, y, _)| x == a && y == b || x == b && y == a);
        found.map_or(base, |g| g.2)
    };
    let mut pairs: BTreeMap<(&str, &str), Nm> = BTreeMap::new();
    for (i, a) in KINDS.into_iter().enumerate() {
        for b in KINDS.into_iter().skip(i) {
            pairs.insert((a, b), gap(theirs(a), theirs(b)));
        }
    }
    let mut by_gap: BTreeMap<Nm, Vec<(&str, &str)>> = BTreeMap::new();
    for (pair, gap) in pairs {
        if gap != base {
            by_gap.entry(gap).or_default().push(pair);
        }
    }
    let is = |o: char, k: &str| match k {
        "SMDPad" => format!("({o}.Type == 'Pad' && {o}.Pad_Type == 'SMD')"),
        "THPad" => format!("({o}.Type == 'Pad' && {o}.Pad_Type != 'SMD')"),
        k => format!("{o}.Type == '{k}'"),
    };
    let mut out = Vec::new();
    for (gap, mut pairs) in by_gap.into_iter().rev() {
        let mut said = Vec::new();
        // One kind against all others is said shorter.
        for k in KINDS {
            let with = |p: &&(&str, &str)| p.0 == k || p.1 == k;
            if pairs.iter().filter(with).count() == KINDS.len() {
                pairs.retain(|p| !with(&p));
                said.push(is('A', k));
            }
        }
        said.extend(pairs.iter().map(|(a, b)| format!("({} && {})", is('A', a), is('B', b))));
        let one = said.len() == 1;
        let said = said.join(" || ");
        out.push((gap, if one { said } else { format!("({said})") }));
    }
    out
}

/// Whether a clearance rule has other distances for arcs than for tracks, or for fills than for
/// other shapes.
fn finer_than_ours(gaps: &[(String, String, Nm)]) -> bool {
    let of = |kind: &str| {
        let mut own: Vec<(&str, Nm)> = Vec::new();
        for (a, b, gap) in gaps {
            for (a, b) in [(a, b), (b, a)] {
                if a == kind && !["Arc", "Track", "Fill", "Region"].contains(&b.as_str()) {
                    own.push((b, *gap));
                }
            }
        }
        own.sort();
        own.dedup();
        own
    };
    of("Arc") != of("Track") || of("Fill") != of("Region")
}

/// Whether KiCad takes two nets for a differential pair.
fn is_pair(a: &str, b: &str) -> bool {
    let place = |s: &str| {
        let letters: Vec<char> = s.chars().collect();
        let at = letters.iter().rposition(|c| !c.is_ascii_digit() && *c != '_')?;
        let other = match letters[at] {
            '+' => '-',
            '-' => '+',
            'P' => 'N',
            'N' => 'P',
            _ => return None,
        };
        let mut twin = letters.clone();
        twin[at] = other;
        Some(twin.into_iter().collect::<String>())
    };
    place(a).is_some_and(|t| t == b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(all: &[&str]) -> (Rules, Report) {
        let mut doc = Document::default();
        doc.rules = all.iter().map(|r| Props::parse(r.as_bytes())).collect();
        doc.classes = vec![Props::parse(b"|NAME=PWR|KIND=0|M0=VCC|M1=GND")];
        let mut report = Report::default();
        let book = RuleBook::read(&doc.rules);
        let classes = super::super::classes(&doc);
        let layers = Layers::default();
        let called =
            Called { classes: &classes, layers: &layers, net: &|n| format!("/{n}"), variants: &[] };
        let r = design_rules(&doc, &book, called, &mut report);
        (r, report)
    }

    #[test]
    fn widths_and_classes() {
        let (r, report) = rules(&[
            "|RULEKIND=Width|NAME=Width|PRIORITY=2|ENABLED=TRUE|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|MINLIMIT=6mil|PREFEREDWIDTH=8mil|MAXLIMIT=100mil",
            "|RULEKIND=Width|NAME=Power|PRIORITY=1|ENABLED=TRUE|SCOPE1EXPRESSION=InNetClass('pwr')|SCOPE2EXPRESSION=All|MINLIMIT=10mil|PREFEREDWIDTH=20mil|MAXLIMIT=100mil",
        ]);
        assert!(report.notes.is_empty(), "{report:?}");
        assert_eq!(r.minimum.track_width, Some(152_400));
        assert_eq!(r.classes[0].track_width, Some(203_200));
        assert_eq!((r.classes[1].name.as_str(), r.classes[1].track_width), ("PWR", Some(508_000)));
        assert_eq!(r.classes[1].nets, ["/VCC", "/GND"]);
        // The strongest comes last.
        assert_eq!(
            r.custom.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["Width", "Power"]
        );
        assert_eq!(r.custom[1].condition, "A.hasNetclass('PWR')");
    }

    #[test]
    fn clearances_between_kinds() {
        let (r, _) = rules(&[
            "|RULEKIND=Clearance|NAME=C|PRIORITY=1|ENABLED=TRUE|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|GAP=6mil|GENERICCLEARANCE=6mil|OBJECTCLEARANCES=ClearanceObj_Arc-ClearanceObj_Poly:100000;ClearanceObj_Track-ClearanceObj_Poly:100000;ClearanceObj_Via-ClearanceObj_Hole:80000",
        ]);
        assert_eq!(r.classes[0].clearance, Some(152_400));
        assert_eq!(r.minimum.hole_clearance, Some(203_200));
        assert_eq!(r.custom.len(), 1);
        assert_eq!(r.custom[0].condition, "(A.Type == 'Track' && B.Type == 'Zone')");
        assert_eq!(r.custom[0].constraints, [Constraint::min("clearance", 254_000)]);
    }

    #[test]
    fn what_cannot_be_said_is_told() {
        let (r, report) = rules(&[
            "|RULEKIND=Height|NAME=H|PRIORITY=1|ENABLED=TRUE|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|MAXHEIGHT=1000mil",
            "|RULEKIND=MatchedLengths|NAME=M|PRIORITY=1|ENABLED=TRUE|SCOPE1EXPRESSION=InxSignalClass('USB')|SCOPE2EXPRESSION=All|TOLERANCE=10mil",
        ]);
        assert_eq!(report.notes[0].items.len(), 2);
        assert_eq!(r.remarks.len(), 2);
        assert!(r.custom.is_empty());
    }

    #[test]
    fn pairs_need_names() {
        assert!(is_pair("USB_DP", "USB_DN") && is_pair("/D+", "/D-") && is_pair("L_P1", "L_N1"));
        assert!(!is_pair("CLK", "CLKB") && !is_pair("A_P", "B_N"));
    }
}
