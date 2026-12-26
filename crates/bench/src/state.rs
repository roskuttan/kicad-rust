//! Solves the circuit and gives the results back to the board.

use crate::element::{Does, Element, End, Terminals};
use crate::input::NOBODY;
use crate::{Bench, Work};
use ecad_board::NetId;
use ecad_roles::PadRef;
use ecad_sim::{Probe, Samples, Simulation};
use ecad_spice::{Dialect, Netlist};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

/// Everything at rest.
#[derive(Clone, PartialEq, Debug)]
pub struct State {
    /// By [`NetId`]. Nets with nothing at them are at zero.
    pub volts: Vec<f64>,
    /// The current into each end of each element.
    pub amps: Vec<Vec<f64>>,
    /// What each part turns into heat, in watts, by its place in [`ecad_roles::Roles::parts`].
    pub watts: Vec<f64>,
    /// How the voltages at pads differ from those of their nets, if the copper was looked at.
    pub drops: HashMap<PadRef, f64>,
    /// How warm each part gets inside, in °C, if the whole board was looked at.
    pub celsius: Vec<f64>,
}

/// A supply with everything that takes from it.
#[derive(Clone, PartialEq, Debug)]
pub struct Supply {
    /// The net that people know it by.
    pub net: NetId,
    pub volts: f64,
    /// What it should have, if that is known.
    pub wanted: Option<f64>,
    /// All that flows out of it.
    pub amps: f64,
    /// The elements that bring its power, the strongest first.
    pub from: Vec<usize>,
}

impl State {
    /// The voltage at a pad.
    pub fn at(&self, bench: &Bench, r: PadRef) -> f64 {
        let net = bench.view().net(r);
        self.volts[net.0 as usize] + self.drops.get(&r).unwrap_or(&0.0)
    }

    /// The current that a pad takes out of its net.
    pub fn at_pads(&self, bench: &Bench) -> HashMap<PadRef, f64> {
        let mut out = HashMap::new();
        for (e, amps) in bench.elements.iter().zip(&self.amps) {
            for (end, amps) in e.ends.iter().zip(amps) {
                if let End::Pad(r) = end {
                    *out.entry(*r).or_insert(0.0) += amps;
                }
            }
        }
        out
    }
}

impl Bench<'_> {
    /// The circuit as text that any SPICE simulator reads, and which terminals make up the current
    /// into each end of each element.
    ///
    /// `cells`: one battery or all of them have this voltage per cell. `drops`: how the voltages at
    /// pads differ from those of their nets.
    fn circuit(
        &self,
        work: Work,
        is_charging: bool,
        cells: Option<(Option<usize>, f64)>,
        drops: &HashMap<PadRef, f64>,
    ) -> (String, Vec<Vec<Terminals>>) {
        let view = self.view();
        let mut text = "* A whole board, with stand-ins for its parts\n".to_owned();
        for (i, net) in self.board.nets.iter().enumerate().filter(|(_, n)| !n.is_empty()) {
            let _ = writeln!(text, "* n{i} is {}", net.replace(['\n', '\r'], " "));
        }
        let own = self.elements.iter().flat_map(|e| &e.ends);
        let own = own.filter_map(|&end| Some((end, end.drop(&view, drops)?)));
        for (end, volts) in own.collect::<BTreeMap<_, _>>() {
            let (at, net) = (end.node(&view, drops), end.node(&view, &HashMap::new()));
            let _ = writeln!(text, "V{at} {at} {net} {volts:e}");
        }
        let mut ends = Vec::new();
        for (i, e) in self.elements.iter().enumerate() {
            let changed = cells.and_then(|(only, volts)| {
                let input =
                    self.inputs.iter().position(|input| input.element == i && input.cells > 0)?;
                let Does::Source { ohms, .. } = e.does else { return None };
                let volts = volts * self.inputs[input].cells as f64;
                let does = Does::Source { volts, ohms };
                only.is_none_or(|only| only == input).then(|| Element { does, ..e.clone() })
            });
            let e = changed.as_ref().unwrap_or(e);
            let nodes: Vec<String> = e.ends.iter().map(|end| end.node(&view, drops)).collect();
            ends.push(e.write(i, work == Work::Most, is_charging, &nodes, &mut text));
        }
        // Nets that only hang on capacitors and the like are held at zero.
        text.push_str(".options rshunt=1e10\n.op\n.end\n");
        (text, ends)
    }

    pub fn to_spice(&self, work: Work) -> String {
        self.circuit(work, false, None, &HashMap::new()).0
    }

    /// Powers the board up and waits until nothing changes any more.
    pub fn run(&self, work: Work) -> Result<State, String> {
        self.run_with(work, false, None, &HashMap::new())
    }

    pub(crate) fn run_with(
        &self,
        work: Work,
        is_charging: bool,
        cells: Option<(Option<usize>, f64)>,
        drops: &HashMap<PadRef, f64>,
    ) -> Result<State, String> {
        let (text, ends) = self.circuit(work, is_charging, cells, drops);
        let netlist = Netlist::parse(&text, Dialect::LTSPICE_PSPICE).map_err(|e| e.to_string())?;
        let simulation = Simulation::new(&netlist).map_err(|e| e.to_string())?;
        let circuit = simulation.circuit();
        let nodes: HashMap<&str, usize> =
            circuit.nodes.iter().enumerate().map(|(i, n)| (n.as_str(), i)).collect();
        let elements: HashMap<&str, usize> =
            circuit.elements.iter().enumerate().map(|(i, e)| (e.name.as_str(), i)).collect();
        // First the voltages of all nodes, then all currents.
        let mut probes: Vec<Probe> = (0..circuit.nodes.len()).map(Probe::Voltage).collect();
        for (name, terminal) in ends.iter().flatten().flatten() {
            let element = *elements.get(name.as_str()).ok_or("an element got lost")?;
            probes.push(Probe::Current { element, terminal: *terminal });
        }
        let analysis = netlist.analysis(".op")?.ok_or("no analysis")?;
        let results =
            simulation.run(&analysis, &probes, &mut |_| true).map_err(|e| e.to_string())?;
        let values: Vec<f64> = results
            .samples
            .iter()
            .map(|s| match s {
                Samples::Real(values) => values.first().copied().unwrap_or(0.0),
                Samples::Complex(_) => 0.0,
            })
            .collect();
        let (at_nodes, mut currents) = values.split_at(circuit.nodes.len());
        let view = self.view();
        let volts_at = |end: End| nodes.get(&*end.node(&view, drops)).map_or(0.0, |&n| at_nodes[n]);
        let mut state = State {
            volts: (0..self.board.nets.len() as u32)
                .map(|n| volts_at(End::Net(NetId(n))))
                .collect(),
            amps: Vec::new(),
            watts: vec![0.0; self.roles.parts.len()],
            drops: drops.clone(),
            celsius: Vec::new(),
        };
        for (e, ends) in self.elements.iter().zip(&ends) {
            let mut amps = Vec::new();
            for end in ends {
                let (own, rest) = currents.split_at(end.len());
                amps.push(own.iter().sum());
                currents = rest;
            }
            crate::copper::ground_of(&e.does, &mut amps);
            let is_source = matches!(e.does, Does::Source { .. });
            if e.part != NOBODY && !is_source {
                let power = e.ends.iter().zip(&amps).map(|(&end, a): (_, &f64)| volts_at(end) * a);
                state.watts[e.part as usize] += power.sum::<f64>();
            }
            state.amps.push(amps);
        }
        Ok(state)
    }

    /// The supplies of the board, those with the most power first.
    pub fn supplies(&self, state: &State) -> Vec<Supply> {
        let view = self.view();
        let mut out: Vec<Supply> = Vec::new();
        let mut places: HashMap<u32, usize> = HashMap::new();
        for (i, nets) in self.rails.nets.iter().enumerate() {
            let is_one = nets.iter().any(|&n| {
                crate::stand::is_supply(&view, n) && !view.is_low(n) && view.on(n).len() >= 2
            });
            let is_made = |e: &Element| {
                matches!(e.does, Does::Linear { .. } | Does::Switching { .. })
                    && e.ends[3].net(&view).is_some_and(|n| self.rails.of(n) == i as u32)
            };
            let is_one = is_one || self.elements.iter().any(is_made);
            if is_one || self.inputs.iter().any(|input| self.rails.of(input.net) == i as u32) {
                let net = self.rails.main(&view, i as u32);
                let wanted = self.rails.volts[i];
                places.insert(i as u32, out.len());
                out.push(Supply {
                    net,
                    volts: state.volts[net.0 as usize],
                    wanted,
                    amps: 0.0,
                    from: Vec::new(),
                });
            }
        }
        let mut brings: Vec<Vec<(f64, usize)>> = vec![Vec::new(); out.len()];
        for (i, (e, amps)) in self.elements.iter().zip(&state.amps).enumerate() {
            let mut own: Vec<(u32, f64)> = Vec::new();
            for (end, amps) in e.ends.iter().zip(amps) {
                let Some(net) = end.net(&view) else { continue };
                let rail = self.rails.of(net);
                match own.iter_mut().find(|o| o.0 == rail) {
                    Some(o) => o.1 += amps,
                    None => own.push((rail, *amps)),
                }
            }
            for (rail, amps) in own {
                let Some(&place) = places.get(&rail) else { continue };
                // Seen from a negative supply everything goes the other way.
                let sign = if out[place].volts < -0.1 { -1.0 } else { 1.0 };
                if -amps * sign > 1e-9 {
                    out[place].amps -= amps * sign;
                    brings[place].push((-amps * sign, i));
                }
            }
        }
        for (supply, mut brings) in out.iter_mut().zip(brings) {
            brings.sort_by(|a, b| b.0.total_cmp(&a.0));
            supply.from = brings.into_iter().map(|b| b.1).collect();
        }
        out.sort_by(|a, b| (b.volts * b.amps).abs().total_cmp(&(a.volts * a.amps).abs()));
        out
    }

    /// How warm a part gets inside, in °C: from the warmth of the whole board, or else by a rule of
    /// thumb for its package, for a board of normal size in still air.
    pub fn celsius(&self, state: &State, part: u32) -> f64 {
        if let Some(celsius) = state.celsius.get(part as usize) {
            return *celsius;
        }
        let watts = state.watts[part as usize].max(0.0);
        self.around + watts * crate::heat::rise(&self.view(), part)
    }
}
