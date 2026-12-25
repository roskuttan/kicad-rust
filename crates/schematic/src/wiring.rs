//! How the nets come together on each sheet, which is what checks look at.

use crate::connection::Carries;
use crate::design::Design;
use crate::island::Island;
use crate::nets::{Nets, build};
use std::collections::{BTreeSet, HashMap};

/// The nets of a design with the islands they are made of.
#[derive(Debug, Clone)]
pub struct Wiring {
    pub nets: Nets,
    /// By sheet. The net of each is its index in `nets.all`.
    pub islands: Vec<Vec<Island>>,
    /// What the names stand for that are those of buses. By the names in [`crate::Driver`].
    pub buses: HashMap<String, Bus>,
    /// The sheets with buses that a net is in, and its name in them. By the index of the net.
    pub in_buses: HashMap<u32, BTreeSet<(usize, String)>>,
}

#[derive(Debug, Clone)]
pub struct Bus {
    /// `D[0..7]`, and not `USB{DP DM}`.
    pub is_vector: bool,
    /// The names of all its nets, also those in buses inside it.
    pub members: BTreeSet<String>,
}

impl Wiring {
    pub fn new(design: &Design) -> Wiring {
        let mut islands = crate::nets::islands(design);
        let mut graph = build(design, islands.clone());
        let mut buses = HashMap::new();
        for (sheet, on) in islands.iter().enumerate() {
            for d in on.iter().flat_map(|i| &i.drivers).filter(|d| d.name.contains(['[', '{'])) {
                if buses.contains_key(&d.name) {
                    continue;
                }
                if let Some((carries, members)) = graph.bus(&d.name, sheet) {
                    let is_vector = carries == Carries::Vector;
                    buses.insert(d.name.clone(), Bus { is_vector, members });
                }
            }
        }
        let names = graph.names_of_islands();
        let uses = graph.names_in_buses();
        let nets = graph.finish();
        let index: HashMap<&str, u32> =
            nets.all.iter().enumerate().map(|(i, n)| (n.name.as_str(), i as u32)).collect();
        let named = islands.iter_mut().flatten().filter(|i| !i.drivers.is_empty());
        for (island, name) in named.zip(names) {
            island.net = index.get(name.as_str()).copied();
        }
        let mut in_buses: HashMap<u32, BTreeSet<(usize, String)>> = HashMap::new();
        for (net, sheet, name) in uses {
            if let Some(&net) = index.get(net.as_str()) {
                in_buses.entry(net).or_default().insert((sheet, name));
            }
        }
        Wiring { islands, buses, in_buses, nets }
    }
}
