//! Where a board lacks the gaps that the mains and isolated circuits need.

use crate::{Carries, Circuit, Circuits, Gap, SOURCE, circuits, gaps, rules::OWN};
use ecad_board::{Board, Footprint, Layer, NetId};
use ecad_drc::Kind;
use ecad_geom::{MM, Nm, Pt};
use ecad_roles::{Kind as PartKind, Roles};
use ecad_rules::Item;
use ecad_sexpr::NodeId;
use ecad_shape::Shape;
use ecad_shape::item::Outlines;
use ecad_signal::Stack;
use std::collections::BTreeMap;

/// Something about the mains or an isolation that is not as it has to be.
#[derive(Clone, PartialEq, Debug)]
pub struct Lack {
    pub text: String,
    pub nodes: Vec<NodeId>,
    /// The gap there and the one that it takes, if it is about one.
    pub gap: Option<[Nm; 2]>,
}

/// The least insulation between two layers that counts as reinforced: IEC 62368-1:2014, G.13.5, for one sheet.
const THROUGH: Nm = MM * 2 / 5;

/// To be said along with whatever is found on a board with the mains.
pub const ASK: &str = "Don't plug it in, and have someone qualified check it";

fn mm(nm: Nm) -> f64 {
    // Never rounded up.
    (f64::from(nm) / f64::from(MM) * 100.0).floor() / 100.0
}

struct Known<'a> {
    board: &'a Board,
    circuits: &'a Circuits,
    /// The net of each item, and the footprint that it is a pad of.
    of: BTreeMap<NodeId, (NetId, Option<u32>)>,
}

impl Known<'_> {
    fn part(&self, node: NodeId) -> Option<u32> {
        self.of.get(&node).and_then(|o| o.1)
    }

    /// A net and what it carries.
    fn name(&self, node: NodeId) -> String {
        let net = self.of.get(&node).map_or(NetId::NONE, |o| o.0);
        let name = self.board.nets.get(net.0 as usize).map_or("", |n| n.as_str());
        match self.circuits.of(net).map(|c| c.carries) {
            _ if name.is_empty() => "copper without a net".to_owned(),
            Some(Carries::Mains { is_sure: true, .. }) => format!("{name} (mains)"),
            Some(Carries::Mains { .. }) => format!("{name} (may be the mains)"),
            Some(Carries::Earth) => format!("{name} (protective earth)"),
            _ => name.to_owned(),
        }
    }
}

fn known<'a>(board: &'a Board, circuits: &'a Circuits) -> Known<'a> {
    let pads = (0..).zip(&board.footprints).flat_map(|(i, f)| f.pads.iter().map(move |p| (p.node, (p.net, Some(i)))));
    let of = pads
        .chain(board.tracks.iter().map(|t| (t.node, (t.net, None))))
        .chain(board.vias.iter().map(|v| (v.node, (v.net, None))))
        .chain(board.zones.iter().map(|z| (z.node, (z.net, None))));
    Known { board, circuits, of: of.collect() }
}

/// Looks for all of it. Costs nothing on boards without mains and isolation.
pub fn lacks(board: &Board, roles: &Roles) -> Vec<Lack> {
    let circuits = circuits(board, roles);
    let mut out = found(board, &circuits);
    out.extend(no_fuse(board, roles, &circuits));
    if let Some(first) = out.first_mut().filter(|_| circuits.mains().is_some()) {
        first.text = format!("{}. {ASK}", first.text);
    }
    out
}

/// A fault in what hangs on the mains can start a fire if no fuse opens the wire.
fn no_fuse(board: &Board, roles: &Roles, circuits: &Circuits) -> Option<Lack> {
    let is_on = |i: usize, c: &Circuit| board.footprints[i].pads.iter().any(|p| c.nets.contains(&p.net));
    let is_sure = |c: &&Circuit| matches!(c.carries, Carries::Mains { is_sure: true, .. });
    circuits.all.iter().filter(is_sure).find_map(|c| {
        let on: Vec<usize> = (0..board.footprints.len()).filter(|&i| is_on(i, c)).collect();
        let plugs = on.iter().filter(|&&i| roles.parts[i].kind == PartKind::Connector);
        let plugs: Vec<&Footprint> = plugs.map(|&i| &board.footprints[i]).collect();
        let has_fuse = on.iter().any(|&i| roles.parts[i].kind == PartKind::Fuse || board.footprints[i].value().to_uppercase().contains("FUSE"));
        // Something has to hang on it, not only more plugs.
        if plugs.is_empty() || plugs.len() == on.len() || has_fuse {
            return None;
        }
        let names: Vec<&str> = plugs.iter().map(|f| f.reference()).collect();
        let text = format!("No fuse opens the mains between {} and the rest of the board, so a fault can start a fire. Put one in the wire that comes in", names.join(", "));
        Some(Lack { text, nodes: plugs.iter().map(|f| f.node).collect(), gap: None })
    })
}

/// What makers of supplies ask for as well, although a board works without it.
pub fn hints(board: &Board, roles: &Roles) -> Vec<String> {
    let circuits = circuits(board, roles);
    let is_varistor = |i: &usize| {
        let f = &board.footprints[*i];
        let about = format!("{} {}", f.lib_id, f.value()).to_uppercase();
        f.reference().starts_with("RV") || ["VARISTOR", "MOV", "RV_DISC", "S10K", "S14K", "S07K"].iter().any(|w| about.contains(w))
    };
    let has_one = (0..board.footprints.len()).filter(is_varistor).any(|i| board.footprints[i].pads.iter().any(|p| circuits.is_mains(p.net)));
    let supply = circuits.barriers.iter().find(|b| b.what == "power supply" && circuits.is_mains(b.nets[0]));
    let text = |b: &crate::Barrier| format!("No varistor lies across the mains before {}, so surges go into it. Most makers ask for one behind the fuse", b.reference);
    supply.filter(|_| !has_one).map(text).into_iter().collect()
}

fn found(board: &Board, circuits: &Circuits) -> Vec<Lack> {
    let mut out = Vec::new();
    for b in circuits.bridged.iter().filter(|b| circuits.ends(b).iter().flatten().any(|&i| matches!(circuits.all[i].carries, Carries::Mains { .. }))) {
        let f = &board.footprints[b.part as usize];
        let text = format!("The two sides of the {} {} are joined elsewhere, so that all of it hangs on the mains", b.what, b.reference);
        out.push(Lack { text, nodes: vec![f.node], gap: None });
    }
    let gaps = gaps(board, circuits);
    if gaps.is_empty() {
        return out;
    }
    let tried = gaps.alone(board, board.clone());
    let found = ecad_drc::check(tried, true);

    let known = known(board, circuits);

    // The narrowest place of each gap, and of each part that has less between its own pads.
    let mut worst: BTreeMap<(usize, Option<u32>), (f64, Place)> = BTreeMap::new();
    for f in &found.findings {
        let Some(rule) = f.rule.as_deref().filter(|r| r.contains(OWN)) else { continue };
        let Some(gap) = gaps.gaps.iter().position(|g| rule.contains(&*g.name)) else { continue };
        let ([a, b, ..], Some(actual), Some(wanted)) = (&f.items[..], f.actual, f.wanted) else { continue };
        let part = known.part(a.node).filter(|p| known.part(b.node) == Some(*p));
        // Between the wires of the mains, the maker of a part knows what it needs.
        if part.is_some() && gaps.gaps[gap].need.kind == crate::Kind::Lines {
            continue;
        }
        let place = Place { nodes: [a.node, b.node], at: f.at, layer: f.layer.clone(), actual, wanted, in_air: f.kind != Kind::Creepage };
        let share = f64::from(actual) / f64::from(wanted.max(1));
        let old = worst.entry((gap, part)).or_insert_with(|| (share, place.clone()));
        if share < old.0 {
            *old = (share, place);
        }
    }
    let mut worst: Vec<_> = worst.into_iter().collect();
    worst.sort_by(|a, b| a.1.0.total_cmp(&b.1.0));
    out.extend(worst.into_iter().map(|((gap, part), (_, place))| place.told(&known, &gaps.gaps[gap], part)));
    out.extend(through(board, circuits));
    if found.rule_error.is_some() || found.left_out > 0 && out.is_empty() {
        let text = format!("The gaps of the mains and of isolated circuits could not be checked against {SOURCE}");
        out.push(Lack { text, nodes: Vec::new(), gap: None });
    }
    out
}

/// Where only thin insulation lies between the mains on one layer and what people can touch on another.
/// Up to 0.4 mm it does not count as reinforced.
fn through(board: &Board, circuits: &Circuits) -> Option<Lack> {
    let one = *circuits.all.iter().find(|c| matches!(c.carries, Carries::Mains { .. }))?.nets.first()?;
    let stack = Stack::of(board);
    let layers: Vec<Layer> = board.layers.iter().map(|l| l.layer).filter(|l| l.is_copper()).collect();
    let is_thin = |a: Layer, b: Layer| stack.distance(a, b).is_some_and(|d| a != b && d < f64::from(THROUGH) / f64::from(MM));
    if !layers.iter().any(|a| layers.iter().any(|b| is_thin(*a, *b))) {
        return None;
    }
    let outlines = Outlines::without_rules(board, 5_000);
    let pieces = ecad_connect::pieces(board);
    let on = |layer: Layer, is_wanted: &dyn Fn(NetId) -> bool| -> Vec<(NodeId, Shape)> {
        let laid = outlines.on(layer).filter_map(|i| {
            let (node, net) = match i {
                Item::Track(t) => (t.node, t.net),
                Item::Via(v) => (v.node, v.net),
                Item::Pad(_, p) => (p.node, p.net),
                _ => return None,
            };
            is_wanted(net).then(|| (node, outlines.shape(i, layer)))
        });
        let poured = pieces.iter().filter(|p| p.layer == layer && is_wanted(p.net)).map(|p| (board.zones[p.zone].node, Shape::Area((*p.copper).clone())));
        laid.chain(poured).collect()
    };
    for &a in &layers {
        let mains = on(a, &|n| circuits.is_mains(n));
        for &b in layers.iter().filter(|b| !mains.is_empty() && is_thin(a, **b)) {
            let others = on(b, &|n| circuits.need(one, n).is_some_and(|n| n.kind == crate::Kind::Reinforced));
            for (m, shape) in &mains {
                let near = shape.bounds().grown(THROUGH);
                let hit = others.iter().find(|(_, o)| o.bounds().touches(&near) && shape.touches(o, THROUGH));
                let Some((o, _)) = hit else { continue };
                let known = known(board, circuits);
                let (at, thick) = (middle(shape), stack.distance(a, b).unwrap_or(0.0));
                let text = format!(
                    "Only {:.2} mm of insulation between {} on {} and {} on {}, near {:.1}, {:.1}. It takes {} mm in one layer (reinforced insulation, IEC 62368-1, G.13.5)",
                    thick, known.name(*m), a.name(), known.name(*o), b.name(), mm(at.x), mm(at.y), mm(THROUGH)
                );
                return Some(Lack { text, nodes: vec![*m, *o], gap: Some([(thick * f64::from(MM)) as Nm, THROUGH]) });
            }
        }
    }
    None
}

fn middle(shape: &Shape) -> Pt {
    let r = shape.bounds();
    Pt { x: r.min.x / 2 + r.max.x / 2, y: r.min.y / 2 + r.max.y / 2 }
}

#[derive(Clone)]
struct Place {
    nodes: [NodeId; 2],
    at: Pt,
    layer: Option<String>,
    actual: Nm,
    wanted: Nm,
    in_air: bool,
}

impl Place {
    fn told(self, known: &Known, gap: &Gap, part: Option<u32>) -> Lack {
        let [a, b] = self.nodes.map(|n| known.name(n));
        let (is, takes) = (mm(self.actual), mm(self.wanted));
        let way = if self.in_air { "through the air" } else { "along the surface" };
        let why = gap.need.why();
        let text = match part {
            Some(p) => {
                let name = known.board.footprints[p as usize].reference();
                format!("The pads of {name} itself are only {is} mm apart {way}, between {a} and {b}. It takes {takes} mm ({why}): another part, or a slot between them")
            }
            None => {
                let on = self.layer.as_deref().map(|l| format!(" on {l}")).unwrap_or_default();
                let at = format!("{:.1}, {:.1}{on}", mm(self.at.x), mm(self.at.y));
                format!("Only {is} mm {way} between {a} and {b}, at {at}. It takes {takes} mm ({why})")
            }
        };
        Lack { text, nodes: self.nodes.to_vec(), gap: Some([self.actual, self.wanted]) }
    }
}
