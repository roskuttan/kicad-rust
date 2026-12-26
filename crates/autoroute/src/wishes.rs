//! What a person wants of the routing.
//!
//! Nothing of this has to be set. Every wish is kept as asked, also where the result gets worse by
//! it, and [`Outcome::notes`](crate::Outcome::notes) says so. Wishes for a board can be kept in the
//! text variables of its project, which KiCad shows and keeps, too:
//!
//! | Variable | Example |
//! | --- | --- |
//! | `ROUTE_FIRST` | `USB_*, CLK` |
//! | `ROUTE_SKIP` | `ANT` |
//! | `ROUTE_LAYERS` | `DDR_*: In2.Cu In4.Cu; SPI: B.Cu` |
//! | `ROUTE_NO_VIAS` | `RF, CLK` |
//! | `ROUTE_WAYS` | `F.Cu across, B.Cu down` |
//! | `ROUTE_VIA_PRICE` | `3 mm` |
//! | `ROUTE_VIAS_IN_PADS` | `yes` |
//! | `ROUTE_GAPS_THROUGH` | `4 mm` |
//! | `ROUTE_WIDTHS` | `+24V: 1 mm; LED*: 0.8 mm` |
//! | `ROUTE_GROUND_VIAS` | `no` |

use crate::task::{MOST_WISHED, Task, ViaSize, Wide};
use ecad_board::{Board, Layer, NetId};
use ecad_geom::{Pt, Rect, Vec2};
use ecad_poly::PolySet;
use ecad_rules::{DEFAULT, Rules, matches_ignoring_case};
use ecad_sexpr::NodeId;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Names are those of nets or of net classes, and may have `*` and `?` in them. What follows the last
/// `/` in the name of a net is enough. The other line of a pair always goes along.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wishes {
    /// Only these nets get tracks. Without any, all do.
    pub only: Vec<String>,
    /// Only what these parts need to be connected.
    pub parts: Vec<String>,
    /// Only what can be connected in here. All tracks stay inside.
    pub area: Option<Rect>,
    /// Nets that are left open.
    pub skip: Vec<String>,
    /// These are laid before all others, one after the other. The rest has to go around them.
    pub first: Vec<String>,
    /// Layers for the tracks of some nets. On others these only leave their pads.
    pub layers: Vec<(String, Vec<String>)>,
    /// Nets whose tracks must not change the layer.
    pub no_vias: Vec<String>,
    /// How most tracks of a layer should run.
    pub ways: Vec<(String, Way)>,
    /// So many millimetres further tracks go to save a via.
    pub via_price: Option<f64>,
    /// Whether vias may be in pads, which costs more at the factory.
    pub vias_in_pads: bool,
    /// Gaps of so many millimetres and more hold through all layers, not only on the same one. Without
    /// a wish it is [`THROUGH`].
    pub gaps_through: Option<f64>,
    /// The width of the tracks of some nets in millimetres, within what the rules allow. They are thinner
    /// only where there is no room.
    pub widths: Vec<(String, f64)>,
    /// No vias of its own between the ground areas of all layers.
    pub no_ground_vias: bool,
    /// What the tracks tell that were there before. All of the wishes above count more.
    pub before: Before,
}

/// What the tracks and vias of a board tell about what its maker wants. [`strip`](crate::strip) gives it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Before {
    /// The nets, and the width in millimetres that most of their tracks had.
    pub widths: Vec<(String, f64)>,
    /// The vias, by the names of their nets. Those that join the areas of a net come back where there is room.
    pub vias: Vec<(String, Pt, ViaSize)>,
}

impl Before {
    /// Looks at some tracks and vias of a board.
    pub(crate) fn of(board: &Board, nodes: &HashSet<NodeId>) -> Before {
        let mut long: BTreeMap<(u32, i32), f64> = BTreeMap::new();
        for t in board.tracks.iter().filter(|t| t.net != NetId::NONE && nodes.contains(&t.node)) {
            *long.entry((t.net.0, t.width)).or_default() += (t.end.vec() - t.start.vec()).length();
        }
        let mut usual: BTreeMap<u32, (f64, i32)> = BTreeMap::new();
        for ((net, width), long) in long {
            let best = usual.entry(net).or_default();
            if long > best.0 {
                *best = (long, width);
            }
        }
        let name = |net: u32| board.nets[net as usize].clone();
        let vias = board.vias.iter().filter(|v| v.net != NetId::NONE && nodes.contains(&v.node));
        let size = |v: &ecad_board::Via| ViaSize { width: v.size_on(v.top) as f64, drill: v.drill as f64 };
        Before {
            widths: usual.into_iter().map(|(net, (_, width))| (name(net), width as f64 / 1e6)).collect(),
            vias: vias.map(|v| (name(v.net.0), v.position, size(v))).collect(),
        }
    }
}

/// Rules that ask for this many millimetres are there for people's safety: between mains and what can be
/// touched, IEC 60664-1 asks for 5 mm along a surface, and for half of that where it is only about a
/// working device. Then 0.2 mm of board between two layers are not enough either.
pub const THROUGH: f64 = 4.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Way {
    Across,
    Down,
}

/// The names of the text variables, in the order of [`Wishes::texts`].
pub const VARIABLES: [&str; 10] = [
    "ROUTE_FIRST",
    "ROUTE_SKIP",
    "ROUTE_LAYERS",
    "ROUTE_NO_VIAS",
    "ROUTE_WAYS",
    "ROUTE_VIA_PRICE",
    "ROUTE_VIAS_IN_PADS",
    "ROUTE_GAPS_THROUGH",
    "ROUTE_WIDTHS",
    "ROUTE_GROUND_VIAS",
];

/// Whether a name in a wish means a net: by its own name, the last part of it, or its class.
pub fn means(name: &str, board: &Board, rules: &Rules, net: NetId) -> bool {
    let full = &board.nets[net.0 as usize];
    // All nets without a class have the default one, so a pattern does not mean that.
    let is_class = |c: &str| matches_ignoring_case(name, c) && (c != DEFAULT || !name.contains(['*', '?']));
    let of_class = || rules.net_class(net).name.split(',').any(is_class);
    matches_ignoring_case(name, full) || full.rsplit('/').next().is_some_and(|s| matches_ignoring_case(name, s)) || of_class()
}

fn list(text: &str) -> Vec<String> {
    text.split([',', ';']).map(str::trim).filter(|t| !t.is_empty()).map(str::to_owned).collect()
}

impl Wishes {
    /// Those that a board's project holds, and what is wrong with them.
    pub fn of(board: &Board) -> (Wishes, Vec<String>) {
        let settings = match &board.beside.settings {
            Some(text) => serde_json::from_str(text).ok(),
            None if board.path.as_os_str().is_empty() => None,
            None => ecad_project::settings_beside(&board.path),
        };
        let texts = VARIABLES.map(|v| settings.as_ref().and_then(|s| Some(s["text_variables"][v].as_str()?.to_owned())));
        Wishes::read(&texts.each_ref().map(|t| t.as_deref().unwrap_or("")))
    }

    /// Reads the texts of [`VARIABLES`], where an empty one is no wish. Also says what is wrong.
    pub fn read(texts: &[&str; 10]) -> (Wishes, Vec<String>) {
        let mut wrong = Vec::new();
        let [first, skip, layers, no_vias, ways, via_price, in_pads, through, widths, ground_vias] = *texts;
        let mut out = Wishes { first: list(first), skip: list(skip), no_vias: list(no_vias), ..Wishes::default() };
        for part in layers.split(';').map(str::trim).filter(|p| !p.is_empty()) {
            // Names of nets may have colons in them, those of layers do not.
            let Some((name, on)) = part.rsplit_once(':').filter(|p| !p.0.trim().is_empty() && !p.1.trim().is_empty()) else {
                wrong.push(format!("{}: {part} should be like NET: In1.Cu In2.Cu", VARIABLES[2]));
                continue;
            };
            let on = on.split([',', ' ']).filter(|l| !l.is_empty()).map(str::to_owned).collect();
            out.layers.push((name.trim().to_owned(), on));
        }
        for part in list(ways) {
            let way = |w: &str| match w.to_lowercase().as_str() {
                "across" => Some(Way::Across),
                "down" => Some(Way::Down),
                _ => None,
            };
            match part.rsplit_once(' ').and_then(|(l, w)| Some((l.trim().to_owned(), way(w)?))) {
                Some(found) => out.ways.push(found),
                None => wrong.push(format!("{}: {part} should be like F.Cu across", VARIABLES[4])),
            }
        }
        for part in widths.split(';').map(str::trim).filter(|p| !p.is_empty()) {
            let width = |w: &str| w.trim().trim_end_matches("mm").trim().parse::<f64>().ok().filter(|w| *w > 0.0 && *w <= 1000.0);
            match part.rsplit_once(':').and_then(|(name, w)| Some((name.trim().to_owned(), width(w)?))).filter(|p| !p.0.is_empty()) {
                Some(found) => out.widths.push(found),
                None => wrong.push(format!("{}: {part} should be like NET: 1.5 mm", VARIABLES[8])),
            }
        }
        let mut length = |text: &str, variable: usize| {
            let number = text.trim().trim_end_matches("mm").trim().parse::<f64>().ok().filter(|n| (0.0..=1000.0).contains(n));
            if number.is_none() && !text.trim().is_empty() {
                wrong.push(format!("{}: {text} should be a length in millimetres", VARIABLES[variable]));
            }
            number
        };
        out.via_price = length(via_price, 5);
        out.gaps_through = if through.trim().eq_ignore_ascii_case("no") { Some(f64::INFINITY) } else { length(through, 7) };
        let mut is_yes = |text: &str, variable: usize| match text.trim().to_lowercase().as_str() {
            "yes" | "1" | "true" | "on" => Some(true),
            "no" | "0" | "false" | "off" => Some(false),
            "" => None,
            _ => {
                wrong.push(format!("{}: {text} should be yes or no", VARIABLES[variable]));
                None
            }
        };
        out.vias_in_pads = is_yes(in_pads, 6) == Some(true);
        out.no_ground_vias = is_yes(ground_vias, 9) == Some(false);
        (out, wrong)
    }

    /// The wishes that are kept with a board, as texts for [`VARIABLES`]. Those without a wish are empty.
    pub fn texts(&self) -> [String; 10] {
        let layers = self.layers.iter().map(|(name, on)| format!("{name}: {}", on.join(" ")));
        let ways = self.ways.iter().map(|(l, w)| format!("{l} {}", if *w == Way::Across { "across" } else { "down" }));
        [
            self.first.join(", "),
            self.skip.join(", "),
            layers.collect::<Vec<_>>().join("; "),
            self.no_vias.join(", "),
            ways.collect::<Vec<_>>().join(", "),
            self.via_price.map_or(String::new(), |p| format!("{p} mm")),
            if self.vias_in_pads { "yes".to_owned() } else { String::new() },
            self.gaps_through.map_or(String::new(), |g| if g.is_finite() { format!("{g} mm") } else { "no".to_owned() }),
            self.widths.iter().map(|(name, w)| format!("{name}: {w} mm")).collect::<Vec<_>>().join("; "),
            if self.no_ground_vias { "no".to_owned() } else { String::new() },
        ]
    }

    /// Whether tracks may come out in another way because of them, and not only fewer of them.
    pub fn shape_tracks(&self) -> bool {
        *self != self.without_shapes()
    }

    /// The same connections with nothing said about how to make them.
    pub fn without_shapes(&self) -> Wishes {
        let Wishes { only, parts, area, skip, before, .. } = self.clone();
        Wishes { only, parts, area, skip, before, ..Wishes::default() }
    }

    /// Looks all names up. Gives a plan for each stage, the last one with all that is to be routed, and
    /// says what does not exist.
    pub fn plans(&self, board: &Board, rules: &Rules) -> (Vec<Plan>, Vec<String>) {
        let mut notes = Vec::new();
        let mut find = |name: &str| -> HashSet<u32> {
            let fits = |net: u32| means(name, board, rules, NetId(net));
            let mut found: HashSet<u32> = (1..board.nets.len() as u32).filter(|&n| fits(n)).collect();
            let others: Vec<u32> = found.iter().filter_map(|&n| Some(rules.coupled_net(NetId(n))?.0)).collect();
            found.extend(others);
            if found.is_empty() {
                notes.push(format!("No net and no net class is called {name}"));
            }
            found
        };
        let mut all = |names: &[String]| -> HashSet<u32> { names.iter().flat_map(|n| find(n)).collect() };
        let only = (!self.only.is_empty()).then(|| all(&self.only));
        let skip = all(&self.skip);
        // What is asked for by name now counts more than what is always left out.
        let nets = only.or_else(|| (!skip.is_empty()).then(|| (1..board.nets.len() as u32).filter(|n| !skip.contains(n)).collect()));
        let no_vias = all(&self.no_vias);
        let stages: Vec<HashSet<u32>> = self.first.iter().map(|name| all(std::slice::from_ref(name))).collect();
        let mut widths = BTreeMap::new();
        for (name, width) in &self.widths {
            widths.extend(all(std::slice::from_ref(name)).into_iter().map(|n| (n, Wide::Asked(width * 1e6))));
        }
        let numbers: HashMap<&str, u32> = (1..).zip(&board.nets[1..]).map(|(i, n)| (n.as_str(), i)).collect();
        for (name, width) in &self.before.widths {
            // Pairs have widths of their own.
            if let Some(&net) = numbers.get(name.as_str()).filter(|n| rules.coupled_net(NetId(**n)).is_none()) {
                widths.entry(net).or_insert(Wide::Before(width * 1e6));
            }
        }
        let vias = self.before.vias.iter().filter_map(|(name, at, size)| Some((*numbers.get(name.as_str())?, at.vec(), *size)));
        let vias = vias.collect();
        let on: Vec<HashSet<u32>> = self.layers.iter().map(|l| all(std::slice::from_ref(&l.0))).collect();

        let mut copper: Vec<Layer> = board.layers.iter().map(|l| l.layer).filter(|l| l.is_copper()).collect();
        copper.sort_by_key(|l| l.copper_depth());
        let mut layer_of = |name: &str| {
            let is_it = |l: &Layer| {
                let own = l.name();
                [own.as_str(), own.trim_end_matches(".Cu"), rules.layer_name(*l)].iter().any(|n| n.eq_ignore_ascii_case(name))
            };
            let found = copper.iter().position(is_it);
            if found.is_none() {
                notes.push(format!("No copper layer is called {name}"));
            }
            found
        };
        let mut layers = BTreeMap::new();
        for (nets, (_, names)) in on.iter().zip(&self.layers) {
            let mask = names.iter().filter_map(|n| layer_of(n)).fold(0, |m, l| m | 1 << l);
            nets.iter().filter(|_| mask != 0).for_each(|&n| _ = layers.insert(n, mask));
        }
        let mut ways = vec![None; copper.len()];
        for (name, way) in &self.ways {
            if let Some(l) = layer_of(name) {
                ways[l] = Some(*way);
            }
        }
        let mut pads = None;
        if !self.parts.is_empty() {
            let mut found = HashSet::new();
            for name in &self.parts {
                let parts: Vec<_> = board.footprints.iter().filter(|f| matches_ignoring_case(name, f.reference())).collect();
                if parts.is_empty() {
                    notes.push(format!("No part is called {name}"));
                }
                found.extend(parts.iter().flat_map(|f| f.pads.iter().map(|p| p.node)));
            }
            pads = Some(found);
        }
        let whole = Plan {
            nets,
            pads,
            area: self.area,
            layers,
            no_vias,
            ways,
            via_price: self.via_price,
            vias_in_pads: self.vias_in_pads,
            gaps_through: self.gaps_through,
            widths,
            vias,
            // Who routes only a part gets nothing else.
            no_ground_vias: self.no_ground_vias || !self.only.is_empty() || !self.parts.is_empty() || self.area.is_some(),
        };
        let is_wanted = |n: &u32| whole.nets.as_ref().is_none_or(|all| all.contains(n));
        let mut plans = Vec::new();
        for nets in stages {
            let nets: HashSet<u32> = nets.into_iter().filter(is_wanted).collect();
            if !nets.is_empty() {
                plans.push(Plan { nets: Some(nets), ..whole.clone() });
            }
        }
        plans.push(whole);
        (plans, notes)
    }
}

/// Wishes with all names looked up, for a [`Task`].
#[derive(Clone, Debug, Default)]
pub struct Plan {
    /// The nets that are routed, or all of them.
    nets: Option<HashSet<u32>>,
    /// The pads that are to be connected, or all of them.
    pads: Option<HashSet<NodeId>>,
    area: Option<Rect>,
    /// Wished layers.
    layers: BTreeMap<u32, u32>,
    no_vias: HashSet<u32>,
    /// For each layer. Empty without wishes.
    pub ways: Vec<Option<Way>>,
    pub via_price: Option<f64>,
    pub vias_in_pads: bool,
    gaps_through: Option<f64>,
    widths: BTreeMap<u32, Wide>,
    /// Vias that were there before.
    pub vias: Vec<(u32, Vec2, ViaSize)>,
    pub no_ground_vias: bool,
}

impl Plan {
    /// From how many nanometres on a gap holds through all layers.
    pub fn through(&self) -> f64 {
        self.gaps_through.unwrap_or(THROUGH) * 1e6
    }

    /// The largest width that tracks may get because of it.
    pub(crate) fn widest(&self) -> f64 {
        self.widths.values().map(|(Wide::Asked(w) | Wide::Before(w))| w.min(MOST_WISHED)).fold(0.0, f64::max)
    }

    /// Whether only some parts are asked for. What else their nets need is not told apart by what is
    /// open once the zones are filled.
    pub fn is_for_parts(&self) -> bool {
        self.pads.is_some()
    }

    /// Whether an open connection that is seen with filled zones is one that is asked for.
    pub fn counts(&self, from: Pt, to: Pt) -> bool {
        !self.is_for_parts() && self.area.is_none_or(|a| a.contains(from) && a.contains(to))
    }

    /// Takes out what is not asked for, and notes how the rest should be.
    pub(crate) fn apply(&self, task: &mut Task) {
        /// How much worse other layers than the wished ones are.
        const ELSEWHERE: f32 = 8.0;
        for n in 0..task.nets.len() {
            if self.nets.as_ref().is_some_and(|all| !all.contains(&(n as u32))) {
                task.nets[n].pins.clear();
            }
            if let Some(area) = &self.area {
                let is_in = |p: &u32| {
                    let pin = &task.pins[*p as usize];
                    if pin.is_pad { area.contains(pin.center.round()) } else { pin.copper.iter().any(|c| c.1.bounds.touches(area)) }
                };
                let pins = task.nets[n].pins.iter().copied().filter(is_in).collect();
                task.nets[n].pins = pins;
            }
            if let Some(pads) = &self.pads {
                task.nets[n].pins = needed(task, n, pads);
            }
            if let Some(&mask) = self.layers.get(&(n as u32)) {
                let dear = task.prices.iter().enumerate().map(|(l, price)| if mask >> l & 1 == 1 { 1.0 / price } else { ELSEWHERE });
                task.nets[n].dear = dear.collect();
            }
            task.nets[n].wished = self.widths.get(&(n as u32)).copied();
            task.nets[n].no_vias |= self.no_vias.contains(&(n as u32));
        }
    }

    /// The part of a board where tracks may be.
    pub(crate) fn area_in(&self, board: PolySet) -> PolySet {
        let Some(Rect { min, max }) = self.area else { return board };
        let mut out = PolySet::from(vec![min, Pt { x: max.x, y: min.y }, max, Pt { x: min.x, y: max.y }]);
        out.intersect(&board);
        out
    }
}

/// The pins of a net that some pads need: these, and for each the nearest that it is not joined to.
fn needed(task: &Task, net: usize, pads: &HashSet<NodeId>) -> Vec<u32> {
    let pins = &task.nets[net].pins;
    let group = |p: u32| task.pins[p as usize].group;
    let asked: BTreeSet<u32> = pins.iter().filter(|&&p| task.pins[p as usize].node.is_some_and(|n| pads.contains(&n))).map(|&p| group(p)).collect();
    let mut groups = asked.clone();
    for &own in &asked {
        let far = |(a, b): (u32, u32)| (task.pins[a as usize].center - task.pins[b as usize].center).length();
        let ways = pins.iter().filter(|&&a| group(a) == own).flat_map(|&a| pins.iter().filter(move |&&b| group(b) != own).map(move |&b| (a, b)));
        groups.extend(ways.min_by(|&x, &y| far(x).total_cmp(&far(y))).map(|w| group(w.1)));
    }
    pins.iter().copied().filter(|&p| groups.contains(&group(p))).collect()
}

/// Copper that some wishes led to, compared with what comes out without them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sum {
    pub open: usize,
    /// In millimetres.
    pub length: f64,
    pub vias: usize,
}

impl Sum {
    pub fn of(found: &crate::Outcome) -> Sum {
        Sum { open: found.open.len(), length: found.copper.length(), vias: found.copper.vias.len() }
    }

    /// Says what is worse here than in another one.
    pub fn costs(&self, without: &Sum) -> String {
        let mut out = Vec::new();
        if self.open > without.open {
            out.push(format!("{} connections more stay open", self.open - without.open));
        }
        if self.length > 1.01 * without.length {
            out.push(format!("tracks are {:.0} mm longer in all", self.length - without.length));
        }
        if self.vias > without.vias {
            out.push(format!("there are {} vias more", self.vias - without.vias));
        }
        if out.is_empty() { "The wishes cost nothing".to_owned() } else { format!("The wishes cost something: {}", out.join(", ")) }
    }
}
