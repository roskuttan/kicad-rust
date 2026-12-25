//! Makes tracks of supplies as wide as their current needs, where there is room.

use crate::polish::{Joint, key};
use crate::task::Power;
use crate::tidy::{Strand, Tidy, track_piece};
use crate::world::Piece;
use ecad_connect::Groups;
use ecad_geom::{Rect, Vec2};
use std::collections::{BTreeSet, HashMap, VecDeque};

/// Tracks are looked at in pieces of this length.
const PIECE: f64 = 250_000.0;
/// Widths are multiples of this.
const STEP: f64 = 50_000.0;
/// More than this is a matter for planes.
const WIDEST: f64 = 3_000_000.0;
/// Supplies whose current is not known get this many times the usual width.
const USUAL: f64 = 2.0;
/// Changes of width that come sooner than so many widths look bad and help little.
const STEADY: f64 = 2.0;

impl Tidy<'_> {
    /// Widens the tracks of supplies and grounds among some nets, inside of an area.
    pub fn widen(&mut self, nets: &BTreeSet<u32>, area: Rect) {
        let mut joints: HashMap<u32, Vec<Joint>> = HashMap::new();
        for joint in self.joints(nets) {
            joints.entry(joint.net).or_default().push(joint);
        }
        let task = self.task;
        // Those that carry most come first, as they take room from others.
        let amps = |n: u32| task.nets[n as usize].power.as_ref().and_then(|p| p.amps).unwrap_or(0.0);
        let mut order: Vec<u32> = nets.iter().copied().collect();
        order.sort_by(|&a, &b| amps(b).total_cmp(&amps(a)));
        for net in order {
            let (Some(power), Some(joints)) = (&task.nets[net as usize].power, joints.get(&net)) else { continue };
            for (i, amps) in self.loads(net, power, joints) {
                let Some(mut parts) = self.widened(&self.strands[i], amps, area) else { continue };
                self.lift(i);
                // Its number stays, as joints know it.
                self.strands[i] = parts.swap_remove(0);
                self.put(i);
                for s in parts {
                    self.strands.push(s);
                    self.put(self.strands.len() - 1);
                }
            }
        }
    }

    /// The tracks of a net with the current that each has to be made for. How the parts share the
    /// current is not known, so all of them count the same.
    fn loads(&self, net: u32, power: &Power, joints: &[Joint]) -> Vec<(usize, Option<f64>)> {
        let own = &self.task.nets[net as usize];
        // Joints, then the pins, then the planes of the net together.
        let first_pin = joints.len();
        let plane = first_pin + own.pins.len();
        let mut groups = Groups::new(plane + 1);
        let place: HashMap<u32, usize> = own.pins.iter().enumerate().map(|(i, &p)| (p, first_pin + i)).collect();
        let mut by_group: HashMap<u32, usize> = HashMap::new();
        for (i, &p) in own.pins.iter().enumerate() {
            let first = *by_group.entry(self.task.pins[p as usize].group).or_insert(first_pin + i);
            groups.join(first, first_pin + i);
        }
        let mut at: HashMap<_, usize> = HashMap::new();
        for (i, j) in joints.iter().enumerate() {
            at.insert(key(net, j.at), i);
            let layers: BTreeSet<usize> = j.ends.iter().map(|e| self.strands[e.0].layer).collect();
            let pins: Vec<u32> = layers.iter().flat_map(|&l| self.pins_at(net, l, j.at)).collect();
            pins.iter().for_each(|p| groups.join(i, place[p]));
            let is_loose = pins.is_empty() && j.ends.len() == 1;
            if !own.planes.is_empty() && (is_loose || !j.vias.is_empty()) {
                groups.join(i, plane);
            }
        }
        power.feeds.windows(2).for_each(|w| groups.join(place[&w[0]], place[&w[1]]));
        let strands: BTreeSet<usize> = joints.iter().flat_map(|j| j.ends.iter().map(|e| e.0)).collect();
        let ends = |i: usize| {
            let p = &self.strands[i].points;
            [at[&key(net, p[0])], at[&key(net, p[p.len() - 1])]]
        };
        let (Some(amps), Some(from)) = (power.amps, power.feeds.first().map(|p| groups.of(place[p]))) else {
            return strands.into_iter().map(|i| (i, power.amps)).collect();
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
            *parts.entry(groups.of(place[&p])).or_default() += 1.0;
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
        strands.into_iter().map(|i| (i, Some(amps * share.get(&i).map_or(0.0, |s| s / all.max(1.0))))).collect()
    }

    /// A track in pieces that are as wide as wished or as there is room, if that is wider than now.
    fn widened(&self, s: &Strand, amps: Option<f64>, area: Rect) -> Option<Vec<Strand>> {
        let task = self.task;
        let class = &task.classes[task.nets[s.net as usize].class];
        let needed = amps.filter(|a| *a > 0.0).map_or(0.0, |a| task.width_for(a, s.layer));
        let wish = needed.max(USUAL * class.width).min(WIDEST).min(class.widest);
        let wish = (wish / STEP).ceil() * STEP;
        if wish > class.widest || wish <= 2.0 * s.half {
            return None;
        }
        // Tracks join pads no wider than these are.
        let pads = task.nets[s.net as usize].pins.iter().map(|&p| &task.pins[p as usize]).filter(|p| p.is_pad);
        let bounds = Rect::of(s.points.iter().map(|p| p.round())).grown(wish as i32);
        let pads: Vec<_> = pads.filter_map(|p| Some((p.width, p.on(s.layer)?))).filter(|p| p.1.bounds.touches(&bounds)).collect();
        let now = 2.0 * s.half;
        // The width that fits in each piece.
        let mut pieces: Vec<(Vec2, Vec2, f64)> = Vec::new();
        for w in s.points.windows(2) {
            let d = w[1] - w[0];
            let count = (d.length() / PIECE).ceil().max(1.0) as usize;
            let at = |i: usize| if i == count { w[1] } else { (w[0] + d.scaled(i as f64 / count as f64)).round().vec() };
            for (a, b) in (0..count).map(|i| (at(i), at(i + 1))) {
                if !area.contains(a.round()) || !area.contains(b.round()) {
                    pieces.push((a, b, now));
                    continue;
                }
                let mut width = wish;
                for (narrow, pad) in &pads {
                    let away = pad.distance_to_line(a, b, wish);
                    if away < wish / 2.0 {
                        width = width.min(narrow.max(2.0 * away));
                    }
                }
                let missing = self.world.missing(&Piece { half: width / 2.0, ..track_piece(s, a, b) }, true);
                width -= 2.0 * missing.max(0.0);
                pieces.push((a, b, ((width + 1.0) / STEP).floor().max(0.0) * STEP));
            }
        }
        pieces.iter_mut().for_each(|p| p.2 = p.2.max(now));
        self.calm(&mut pieces, now);
        if pieces.iter().all(|p| p.2 <= now) {
            return None;
        }
        let mut out: Vec<Strand> = Vec::new();
        for (a, b, width) in pieces {
            let half = width / 2.0;
            match out.last_mut() {
                Some(l) if l.half == half => l.points.push(b),
                _ => out.push(Strand { half, points: vec![a, b], handles: Vec::new(), ..s.clone() }),
            }
        }
        for s in &mut out {
            s.points = crate::route::straightened(std::mem::take(&mut s.points));
        }
        Some(out)
    }

    /// Takes back width where it would change too often.
    fn calm(&self, pieces: &mut [(Vec2, Vec2, f64)], now: f64) {
        let long = |p: &(Vec2, Vec2, f64)| (p.1 - p.0).length();
        // One width for all if that is not much less.
        let whole: f64 = pieces.iter().map(long).sum();
        let mean = pieces.iter().map(|p| p.2 * long(p)).sum::<f64>() / whole.max(1.0);
        let least = pieces.iter().map(|p| p.2).fold(f64::INFINITY, f64::min);
        if least >= 0.8 * mean {
            pieces.iter_mut().for_each(|p| p.2 = least);
            return;
        }
        // The widest runs that are too short come down to what is next to them.
        loop {
            let mut worst: Option<(f64, usize, usize, f64)> = None;
            let mut i = 0;
            while i < pieces.len() {
                let width = pieces[i].2;
                let mut j = i;
                while j < pieces.len() && pieces[j].2 >= width {
                    j += 1;
                }
                let mut from = i;
                while from > 0 && pieces[from - 1].2 >= width {
                    from -= 1;
                }
                let run: f64 = pieces[from..j].iter().map(long).sum();
                let before = if from > 0 { pieces[from - 1].2 } else { 0.0 };
                let after = pieces.get(j).map_or(0.0, |p| p.2);
                let down = before.max(after);
                if down > 0.0 && width > now && run < STEADY * width && worst.is_none_or(|w| width > w.0) {
                    worst = Some((width, from, j, down.max(now)));
                }
                i += 1;
            }
            let Some((_, from, to, down)) = worst else { break };
            pieces[from..to].iter_mut().for_each(|p| p.2 = p.2.min(down));
        }
    }
}
