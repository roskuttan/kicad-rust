//! How much current the tracks and vias of supplies carry.

use crate::grid::Grid;
use crate::plane::Islands;
use crate::polish::{Joint, key};
use crate::route::Router;
use crate::task::Power;
use crate::tidy::Tidy;
use ecad_connect::Groups;
use ecad_geom::Vec2;
use std::collections::{BTreeSet, HashMap, VecDeque};

/// What a pad of a capacitor and the like counts, compared with others.
const IDLE: f64 = 0.05;

/// The pieces that planes of some nets fall into.
pub struct Planes {
    grid: Grid,
    of: HashMap<u32, Islands>,
}

impl Planes {
    pub fn new(router: &mut Router<'_>, nets: &[u32]) -> Planes {
        let grid = router.maps.grid.clone();
        Planes { of: nets.iter().filter_map(|&n| Some((n, router.islands_now(n)?))).collect(), grid }
    }

    pub fn at(&self, net: u32, layer: usize, p: Vec2) -> Option<u32> {
        self.of.get(&net)?.at_cell(&self.grid, layer * self.grid.sheet + self.grid.nearest(p))
    }

    pub fn cell(&self, p: Vec2) -> u32 {
        self.grid.nearest(p) as u32
    }
}

/// The current that tracks and vias of a net have to be made for, by their numbers. None where
/// nothing is known about it.
pub struct Loads {
    pub strands: Vec<(usize, Option<f64>)>,
    pub vias: Vec<(usize, f64)>,
}

impl Tidy<'_> {
    /// How the parts share the current is not known, so all of them count the same.
    pub(crate) fn loads(&self, net: u32, power: &Power, joints: &[Joint], planes: &Planes) -> Loads {
        let own = &self.task.nets[net as usize];
        // Joints, then the pins, then the pieces of planes.
        let first_pin = joints.len();
        let first_plane = first_pin + own.pins.len();
        let islands = planes.of.get(&net);
        let mut groups = Groups::new(first_plane + islands.map_or(0, |i| i.sizes.len()));
        let place: HashMap<u32, usize> = own.pins.iter().enumerate().map(|(i, &p)| (p, first_pin + i)).collect();
        let mut by_group: HashMap<u32, usize> = HashMap::new();
        for (i, &p) in own.pins.iter().enumerate() {
            let pin = &self.task.pins[p as usize];
            groups.join(*by_group.entry(pin.group).or_insert(first_pin + i), first_pin + i);
            // Pads without spokes lie in the plane.
            for layer in (0..self.task.layers.len()).filter(|l| pin.layers() >> l & 1 == 1) {
                if let Some(island) = planes.at(net, layer, pin.center) {
                    groups.join(first_pin + i, first_plane + island as usize);
                }
            }
        }
        for (pin, island) in islands.iter().flat_map(|i| &i.joined) {
            if let Some(&i) = place.get(pin) {
                groups.join(i, first_plane + *island as usize);
            }
        }
        let mut at: HashMap<_, usize> = HashMap::new();
        for (i, j) in joints.iter().enumerate() {
            at.insert(key(net, j.at), i);
            let mut layers: BTreeSet<usize> = j.ends.iter().map(|e| self.strands[e.0].layer).collect();
            if !j.vias.is_empty() {
                layers.extend(0..self.task.layers.len());
            }
            for l in layers {
                self.pins_at(net, l, j.at).for_each(|p| groups.join(i, place[&p]));
                if let Some(island) = planes.at(net, l, j.at) {
                    groups.join(i, first_plane + island as usize);
                }
            }
        }
        power.feeds.windows(2).for_each(|w| groups.join(place[&w[0]], place[&w[1]]));
        let strands: BTreeSet<usize> = joints.iter().flat_map(|j| j.ends.iter().map(|e| e.0)).collect();
        let ends = |i: usize| {
            let p = &self.strands[i].points;
            [at[&key(net, p[0])], at[&key(net, p[p.len() - 1])]]
        };
        let (Some(amps), Some(from)) = (power.amps, power.feeds.first().map(|p| groups.of(place[p]))) else {
            return Loads { strands: strands.into_iter().map(|i| (i, power.amps)).collect(), vias: Vec::new() };
        };
        let mut next: HashMap<usize, Vec<(usize, usize)>> = HashMap::new();
        for &i in &strands {
            let [a, b] = ends(i).map(|j| groups.of(j));
            if a != b {
                next.entry(a).or_default().push((i, b));
                next.entry(b).or_default().push((i, a));
            }
        }
        // The parts behind each place, seen from where the current comes from.
        let mut parts: HashMap<usize, f64> = HashMap::new();
        for &p in own.pins.iter().filter(|p| self.task.pins[**p as usize].is_pad) {
            *parts.entry(groups.of(place[&p])).or_default() += if power.idle.contains(&p) { IDLE } else { 1.0 };
        }
        parts.remove(&from);
        let all: f64 = parts.values().sum();
        let mut order = vec![(from, None)];
        let mut seen: BTreeSet<usize> = [from].into();
        let mut queue = VecDeque::from([from]);
        while let Some(a) = queue.pop_front() {
            for &(strand, b) in next.get(&a).into_iter().flatten() {
                if seen.insert(b) {
                    order.push((b, Some((strand, a))));
                    queue.push_back(b);
                }
            }
        }
        let mut share: HashMap<usize, f64> = HashMap::new();
        for &(b, way) in order.iter().rev() {
            let Some((strand, a)) = way else { continue };
            let behind = parts.get(&b).copied().unwrap_or(0.0);
            share.insert(strand, behind);
            *parts.entry(a).or_default() += behind;
        }
        let load = |i: usize| amps * share.get(&i).map_or(0.0, |s| s / all.max(IDLE));
        let mut vias = Vec::new();
        for j in joints.iter().filter(|j| !j.vias.is_empty()) {
            let most = j.ends.iter().map(|e| load(e.0)).fold(0.0, f64::max);
            vias.extend(j.vias.iter().map(|&v| (v, most)));
        }
        Loads { strands: strands.into_iter().map(|i| (i, Some(load(i)))).collect(), vias }
    }

    /// Puts more vias next to those that carry much.
    pub fn strengthen(&mut self, planes: &Planes, nets: &BTreeSet<u32>, area: ecad_geom::Rect) {
        /// More than this for one place would take too much room.
        const MOST: usize = 6;
        const WARMING: f64 = 10.0;
        let mut joints: HashMap<u32, Vec<Joint>> = HashMap::new();
        for joint in self.joints(nets) {
            joints.entry(joint.net).or_default().push(joint);
        }
        let task = self.task;
        for &net in nets {
            let (Some(power), Some(joints)) = (&task.nets[net as usize].power, joints.get(&net)) else { continue };
            if task.nets[net as usize].no_vias {
                continue;
            }
            for (via, amps) in self.loads(net, power, joints, planes).vias {
                let v = self.vias[via].clone();
                let hole = ecad_signal::current::Barrel { hole: v.drill / 1e6, plating: ecad_signal::current::PLATING, length: 1.6 };
                let wanted = (amps / hole.amps_for(WARMING)).ceil().min(MOST as f64) as usize;
                if wanted < 2 || !area.contains(v.at.round()) {
                    continue;
                }
                let Some(joint) = joints.iter().find(|j| j.vias.contains(&via)) else { continue };
                // What meets here, on which layers.
                let mut layers: Vec<(usize, f64)> = joint.ends.iter().map(|e| (self.strands[e.0].layer, self.strands[e.0].half)).collect();
                layers.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.total_cmp(&a.1)));
                layers.dedup_by_key(|l| l.0);
                for _ in 1..wanted {
                    if !self.add_company(&v, &layers, planes) {
                        break;
                    }
                }
            }
        }
    }

    /// Adds a via close to one, joined to it on some layers and in the pieces of planes there.
    fn add_company(&mut self, v: &crate::tidy::PlacedVia, layers: &[(usize, f64)], planes: &Planes) -> bool {
        use crate::tidy::{PlacedVia, Strand, via_piece};
        use crate::world::Piece;
        const STEP: f64 = 50_000.0;
        const FAR: f64 = 1_500_000.0;
        let ways = (0..8).map(|i| Vec2::new(1.0, 0.0).rotated(ecad_geom::Angle(45.0 * i as f64)));
        let ways: Vec<Vec2> = ways.collect();
        let near = v.drill + self.task.hole_gap;
        let islands: Vec<Option<u32>> = (0..self.task.layers.len()).map(|l| planes.at(v.net, l, v.at)).collect();
        let mut best: Option<(f64, PlacedVia, Vec<Strand>)> = None;
        for i in 0..((FAR - near) / STEP) as usize {
            let far = near + i as f64 * STEP;
            if best.as_ref().is_some_and(|b| b.0 <= far) {
                break;
            }
            for way in &ways {
                let at = (v.at + way.scaled(far)).round().vec();
                let new = PlacedVia { at, cell: planes.cell(at), handle: None, ..v.clone() };
                if !self.world.fits(&via_piece(self.task, &new)) {
                    continue;
                }
                if (0..islands.len()).any(|l| islands[l].is_some() && planes.at(v.net, l, at) != islands[l]) {
                    continue;
                }
                let mut links = Vec::new();
                let mut cost = far;
                for &(layer, half) in layers {
                    let lies_in = |s: &Strand| {
                        s.net == v.net && s.layer == layer && s.half >= v.half && s.points.windows(2).any(|w| crate::solid::point_to_side(at, w[0], w[1]) + v.half <= s.half + 1.0)
                    };
                    if self.strands.iter().any(lies_in) {
                        cost -= 0.5 * far / layers.len() as f64;
                        continue;
                    }
                    let link = Strand { net: v.net, wire: usize::MAX, layer, half: half.min(v.half), points: vec![v.at, at], handles: Vec::new() };
                    links.push(link);
                }
                let fits = |s: &Strand| self.world.fits(&Piece { net: s.net, layers: 1 << s.layer, a: v.at, b: at, half: s.half, drill: 0.0 });
                if best.as_ref().is_none_or(|b| cost < b.0) && links.iter().all(fits) {
                    best = Some((cost, new, links));
                }
            }
        }
        let Some((_, mut via, links)) = best else { return false };
        via.handle = Some(self.world.add(via_piece(self.task, &via)));
        self.vias.push(via);
        for link in links {
            self.strands.push(link);
            self.put(self.strands.len() - 1);
        }
        true
    }
}
