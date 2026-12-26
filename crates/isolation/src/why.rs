//! Why there is so much room around a net or a part.

use crate::circuits::apart;
use crate::pins::has_slot;
use crate::{Barrier, Carries, Circuits, Kind, Lack, Need, SOURCE, circuits, lacks};
use ecad_advice::{Because, Verdict};
use ecad_board::{Board, NetId};
use ecad_geom::{MM, Nm};
use ecad_roles::Roles;
use ecad_sexpr::NodeId;
use std::collections::BTreeSet;

fn because(verdict: Verdict, says: String) -> Because {
    Because { verdict, says, marks: Vec::new(), fix: None }
}

fn mm(nm: Nm) -> String {
    let hundredths = (f64::from(nm) / f64::from(MM) * 100.0).floor() / 100.0;
    format!("{hundredths} mm")
}

/// What is known about the mains and the isolated circuits of a board, for answers about its copper and parts.
pub struct Reasons {
    circuits: Circuits,
    lacks: Vec<Lack>,
}

impl Reasons {
    pub fn new(board: &Board, roles: &Roles) -> Reasons {
        let circuits = circuits(board, roles);
        let is_any = circuits.mains().is_some() || !circuits.barriers.is_empty();
        Reasons { lacks: if is_any { lacks(board, roles) } else { Vec::new() }, circuits }
    }

    /// About a track or via of a net. Nothing if it needs no more room than others.
    pub fn of_copper(&self, board: &Board, net: NetId, node: NodeId) -> Vec<Because> {
        let mut needs: Vec<(Need, NetId)> = (1..board.nets.len() as u32).filter_map(|n| Some((self.circuits.need(net, NetId(n))?, NetId(n)))).collect();
        needs.sort_by_key(|n| std::cmp::Reverse((n.0.creepage, n.0.kind)));
        let mut seen = BTreeSet::new();
        needs.retain(|n| seen.insert(n.0.kind));
        let Some(&(widest, other)) = needs.first() else { return Vec::new() };
        let name = |n: NetId| board.nets[n.0 as usize].as_str();
        let says = match self.circuits.of(net).map(|c| c.carries) {
            Some(Carries::Mains { volts, is_sure }) => {
                let is = if is_sure { "It carries the mains" } else { "It may carry the mains, as it only goes to a plug that is switched" };
                let of = |k: Kind| needs.iter().find(|n| n.0.kind == k).map(|n| mm(n.0.creepage));
                let mut gaps = Vec::new();
                gaps.extend(of(Kind::Reinforced).map(|g| format!("{g} to all that people can touch")));
                gaps.extend(of(Kind::Lines).map(|g| format!("{g} to the other wire")));
                gaps.extend(of(Kind::Basic).map(|g| format!("{g} to protective earth")));
                format!("{is}, taken as {volts} V, so it keeps {}, by {SOURCE}.", gaps.join(", "))
            }
            _ => format!("It keeps {} to {}, by {SOURCE}: {}.", mm(widest.creepage), name(other), widest.why().split(", ").next().unwrap_or_default()),
        };
        let mut out = vec![because(Verdict::Fact, says)];
        out.extend(self.lacks_of(&[node]));
        out
    }

    /// About a part that isolates, or whose pins got more room.
    pub fn of_part(&self, board: &Board, part: u32) -> Vec<Because> {
        let Some(f) = board.footprints.get(part as usize) else { return Vec::new() };
        let mut out = Vec::new();
        let is_it = |b: &&Barrier| b.part == part;
        if let Some(b) = self.circuits.barriers.iter().find(is_it)
            && let Some(need) = self.circuits.need(b.nets[0], b.nets[1])
        {
            let [a, c] = b.nets.map(|n| board.nets[n.0 as usize].as_str());
            let own = apart(f, &b.sides);
            let says = format!("It keeps {a} and {c} apart. That takes {} along the surface: {}.", mm(need.creepage), need.why());
            out.push(because(Verdict::Fact, says));
            if own >= need.creepage {
                out.push(because(Verdict::Good, format!("Its two sides are {} apart, and no track or copper area runs between them.", mm(own))));
            } else if has_slot(f) {
                let says = format!("Its two sides are only {} apart, so there is a slot between them, and the way along the surface goes around it.", mm(own));
                out.push(because(Verdict::Fact, says));
            }
        }
        let mut nodes: Vec<NodeId> = f.pads.iter().map(|p| p.node).collect();
        nodes.push(f.node);
        out.extend(self.lacks_of(&nodes));
        out
    }

    fn lacks_of(&self, nodes: &[NodeId]) -> Vec<Because> {
        let here = self.lacks.iter().filter(|l| l.nodes.iter().any(|n| nodes.contains(n)));
        here.map(|l| because(Verdict::Flaw, format!("{}.", l.text))).collect()
    }
}
