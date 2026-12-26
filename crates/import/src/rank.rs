//! Copper areas that lie on each other or belong together.

use crate::board::*;
use crate::outline;
use ecad_geom::Chain;
use ecad_poly::PolySet;
use std::collections::HashMap;

impl Board {
    /// Zones with the same outline and net on several layers become one.
    pub fn merge_zones(&mut self) {
        let mut all: Vec<Zone> = Vec::new();
        let mut known: HashMap<Vec<Vec<ecad_geom::Pt>>, Vec<usize>> = HashMap::new();
        for z in std::mem::take(&mut self.zones) {
            if z.teardrop {
                all.push(z);
                continue;
            }
            let shape = z.outline.iter().map(|c: &Chain| c.points().to_vec()).collect();
            let same = known.entry(shape).or_default();
            let fits = |at: &&usize| {
                let o = &all[**at];
                let share = o.layers.iter().any(|l| z.layers.contains(l));
                (o.net, &o.name, o.keepout, o.empty) == (z.net, &z.name, z.keepout, z.empty)
                    && !share
                    && o.fills.is_empty() == z.fills.is_empty()
            };
            match same.iter().find(fits).copied() {
                Some(at) => {
                    all[at].layers = all[at].layers | z.layers;
                    all[at].fills.extend(z.fills);
                }
                None => {
                    same.push(all.len());
                    all.push(z);
                }
            }
        }
        self.zones = all;
    }

    /// Of areas that overlap, those whose copper is there come before those that made room.
    pub fn rank_zones(&mut self) {
        let zones = &self.zones;
        let is_copper =
            |z: &&(usize, &Zone)| z.1.keepout.is_none() && !z.1.teardrop && z.1.net != 0;
        let own: Vec<(usize, &Zone)> = zones.iter().enumerate().collect();
        let own: Vec<(usize, &Zone)> = own.iter().filter(is_copper).copied().collect();
        let areas: Vec<PolySet> = own.iter().map(|(_, z)| outline::area(&z.outline)).collect();
        // For each zone, those that have to come before it.
        let mut before: Vec<Vec<usize>> = vec![Vec::new(); own.len()];
        for i in 0..own.len() {
            for j in i + 1..own.len() {
                let (a, b) = (own[i].1, own[j].1);
                let common = a.layers.iter().find(|l| b.layers.contains(*l));
                let Some(layer) = common.filter(|_| a.net != b.net) else { continue };
                let (p, q) = (areas[i].bounds(), areas[j].bounds());
                if p.max.x <= q.min.x
                    || q.max.x <= p.min.x
                    || p.max.y <= q.min.y
                    || q.max.y <= p.min.y
                {
                    continue;
                }
                let mut both = areas[i].clone();
                both.intersect(&areas[j]);
                if both.area() < 1e8 {
                    continue;
                }
                let share = |z: &Zone| {
                    let mut copper = PolySet::new();
                    z.fills.iter().filter(|f| f.0 == layer).for_each(|f| copper.push(f.1.clone()));
                    copper.intersect(&both);
                    copper.area()
                };
                // The one with more than half of it wins. Ask the simpler one first.
                let points = |z: &Zone| z.fills.iter().map(|f| f.1.len()).sum::<usize>();
                let is_simpler = points(a) < points(b);
                let own = share(if is_simpler { a } else { b });
                let first = if own > both.area() / 2.0 {
                    is_simpler
                } else {
                    let other = share(if is_simpler { b } else { a });
                    let (x, y) = if is_simpler { (own, other) } else { (other, own) };
                    if x == y { areas[i].area() < areas[j].area() } else { x > y }
                };
                if first { before[j].push(i) } else { before[i].push(j) }
            }
        }
        let mut rank = vec![0_u32; own.len()];
        // Each one is stronger than all that come after it.
        for _ in 0..own.len() {
            let mut changed = false;
            for i in 0..own.len() {
                for j in &before[i] {
                    if rank[*j] <= rank[i] && rank[i] < own.len() as u32 {
                        rank[*j] = rank[i] + 1;
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        let numbers: Vec<usize> = own.iter().map(|o| o.0).collect();
        for (at, rank) in numbers.into_iter().zip(rank) {
            self.zones[at].priority = rank;
        }
    }
}
