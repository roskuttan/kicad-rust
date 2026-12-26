//! Takes the last flaws out of finished tracks: tiny pieces, odd angles, and ends that are not in the
//! middle of their pads. For that, vias and places where tracks meet move a bit.

use crate::route::straightened;
use crate::tidy::{Strand, Tidy, corner, elbows, is_octilinear, via_piece};
use ecad_geom::{Rect, Vec2};
use std::collections::{BTreeMap, BTreeSet};

/// Sides that are shorter than this look like mistakes.
const TINY: f64 = 100_000.0;
/// Vias and joints are not moved further than this at once.
const NEAR: f64 = 400_000.0;
/// Ends on long pads may move more.
const ON_PAD: f64 = 1_500_000.0;
/// The least that a change has to gain.
const WORTH: f64 = 500.0;

/// The length of a track, with something added for all that does not look right.
fn looks(points: &[Vec2], half: f64) -> f64 {
    let width = 2.0 * half;
    let sides = points.windows(2).map(|w| {
        let d = w[1] - w[0];
        let long = d.length();
        let odd = if is_octilinear(d) { 0.0 } else { 0.1 * long + 0.5 * width };
        let tiny = if long < TINY { (0.7 - 0.5 * long / TINY) * width } else { 0.0 };
        long + odd + tiny
    });
    sides.sum::<f64>() + points.windows(3).map(|w| corner(w[0], w[1], w[2], half)).sum::<f64>()
}

fn is_flawed(a: Vec2, b: Vec2) -> bool {
    let d = b - a;
    !is_octilinear(d) || d.length() < TINY
}

/// Where two lines cross, each given by a point and a direction.
fn crossing(a: Vec2, d: Vec2, b: Vec2, e: Vec2) -> Option<Vec2> {
    let turn = d.cross(e);
    (turn.abs() > 1e-3 * d.length() * e.length()).then(|| a + d.scaled((b - a).cross(e) / turn))
}

const WAYS: [Vec2; 4] = [Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0), Vec2::new(1.0, -1.0)];

/// Where ends of tracks of a net meet.
pub(crate) struct Joint {
    pub net: u32,
    pub at: Vec2,
    /// Strands, and whether it is their last point.
    pub ends: Vec<(usize, bool)>,
    pub vias: Vec<usize>,
}

pub(crate) type Key = (u32, u64, u64);

pub(crate) fn key(net: u32, p: Vec2) -> Key {
    (net, p.x.to_bits(), p.y.to_bits())
}

impl Tidy<'_> {
    /// Makes the tracks of some nets look better, as far as they are inside of an area.
    pub fn polish(&mut self, nets: &BTreeSet<u32>, area: Rect) {
        while self.merge(nets) {}
        for _ in 0..4 {
            let mut changed = false;
            for joint in self.joints(nets).iter().filter(|j| area.contains(j.at.round())) {
                changed |= self.settle(joint);
            }
            for i in 0..self.strands.len() {
                let s = &self.strands[i];
                let is_wanted = nets.contains(&s.net) && s.points.iter().all(|p| area.contains(p.round()));
                changed |= is_wanted && self.smooth(i);
            }
            if !changed {
                break;
            }
        }
    }

    pub(crate) fn joints(&self, nets: &BTreeSet<u32>) -> Vec<Joint> {
        let mut all: BTreeMap<Key, Joint> = BTreeMap::new();
        let mut at = |net: u32, p: Vec2, f: &dyn Fn(&mut Joint)| {
            f(all.entry(key(net, p)).or_insert_with(|| Joint { net, at: p, ends: Vec::new(), vias: Vec::new() }));
        };
        for (i, s) in self.strands.iter().enumerate().filter(|(_, s)| nets.contains(&s.net)) {
            at(s.net, s.points[0], &|j| j.ends.push((i, false)));
            at(s.net, s.points[s.points.len() - 1], &|j| j.ends.push((i, true)));
        }
        for (i, v) in self.vias.iter().enumerate().filter(|(_, v)| nets.contains(&v.net)) {
            at(v.net, v.at, &|j| j.vias.push(i));
        }
        all.into_values().collect()
    }

    /// Makes one strand of two where nothing else is.
    fn merge(&mut self, nets: &BTreeSet<u32>) -> bool {
        let count = self.strands.len();
        for joint in self.joints(nets) {
            let [(a, a_last), (b, b_last)] = joint.ends[..] else { continue };
            // What was joined before has other ends now.
            let ends = |s: &Strand, last: bool| s.points.get(if last { s.points.len().wrapping_sub(1) } else { 0 }) == Some(&joint.at);
            let (s, t) = (&self.strands[a], &self.strands[b]);
            let is_same = a != b && s.layer == t.layer && s.half == t.half && ends(s, a_last) && ends(t, b_last);
            if !is_same || !joint.vias.is_empty() || self.is_on_pin(s.net, s.layer, joint.at) || self.is_plane_end(s.net, joint.at) {
                continue;
            }
            let mut points = s.points.clone();
            let mut more = t.points.clone();
            if !a_last { points.reverse() }
            if b_last { more.reverse() }
            points.extend_from_slice(&more[1..]);
            self.lift(a);
            self.lift(b);
            self.strands[b].points.clear();
            self.strands[a].points = straightened(points);
            self.put(a);
            // The far end of the second one is an end of the first now, so it has to wait for the next
            // time.
        }
        self.strands.retain(|s| !s.points.is_empty());
        self.strands.len() < count
    }

    fn is_on_pin(&self, net: u32, layer: usize, p: Vec2) -> bool {
        self.pins_at(net, layer, p).next().is_some()
    }

    pub(crate) fn pins_at(&self, net: u32, layer: usize, p: Vec2) -> impl Iterator<Item = u32> {
        let near = p.round();
        let task = self.task;
        task.nets[net as usize].pins.iter().copied().filter(move |&i| {
            task.pins[i as usize].on(layer).is_some_and(|s| s.bounds.contains(near) && s.distance(p, 1.0) == 0.0)
        })
    }

    /// The pads that a via of a net at `p` stands in, with a layer of each.
    pub(crate) fn pads_with_via(&self, net: u32, p: Vec2) -> Vec<(usize, u32)> {
        let pins = self.task.nets[net as usize].pins.iter().filter(|&&i| self.task.pins[i as usize].takes_vias);
        let inside = pins.filter_map(|&i| {
            let on = self.task.pins[i as usize].copper.iter().find(|c| c.1.distance(p, 1.0) == 0.0)?;
            Some((on.0.trailing_zeros() as usize, i))
        });
        inside.collect()
    }

    /// Moves a joint to where its tracks look best.
    fn settle(&mut self, joint: &Joint) -> bool {
        let net = joint.net;
        // An earlier change may have moved it.
        let own = |s: &Strand, last: bool| if last { s.points[s.points.len() - 1] } else { s.points[0] };
        if joint.ends.is_empty() || joint.ends.iter().any(|&(i, last)| own(&self.strands[i], last) != joint.at) {
            return false;
        }
        let layers: BTreeSet<usize> = joint.ends.iter().map(|e| self.strands[e.0].layer).collect();
        let mut pins: Vec<(usize, u32)> = layers.iter().flat_map(|&l| self.pins_at(net, l, joint.at).map(move |p| (l, p))).collect();
        if !joint.vias.is_empty() {
            pins.extend(self.pads_with_via(net, joint.at));
        }
        pins.dedup_by_key(|p| p.1);
        if pins.is_empty() && joint.vias.is_empty() && (joint.ends.len() == 1 || self.is_plane_end(net, joint.at)) {
            return false;
        }
        let middles: Vec<_> = pins.iter().filter_map(|&(_, p)| self.task.pins[p as usize].middle).collect();
        if middles.len() < pins.len() {
            return false;
        }
        let paths: Vec<Vec<Vec2>> = joint.ends.iter().map(|&(i, last)| {
            let mut points = self.strands[i].points.clone();
            if last { points.reverse() }
            points
        }).collect();
        let halves: Vec<f64> = joint.ends.iter().map(|e| self.strands[e.0].half).collect();
        let off = |p: Vec2| middles.iter().map(|m| (m.closest(p) - p).length()).fold(0.0, f64::max);
        let is_pair = paths.len() == 2 && layers.len() == 1;
        let bend = |p: Vec2, a: &[Vec2], b: &[Vec2]| if is_pair { corner(a[1], p, b[1], halves[0].min(halves[1])) } else { 0.0 };
        let old: f64 = paths.iter().zip(&halves).map(|(p, h)| looks(p, *h)).sum::<f64>()
            + 2.0 * off(joint.at)
            + if is_pair { bend(joint.at, &paths[0], &paths[1]) } else { 0.0 };

        // Lines on which one of the tracks would look right.
        let mut lines: Vec<(Vec2, Vec2)> = Vec::new();
        for p in &paths {
            let turns = p[1..].iter().take(3).flat_map(|&q| WAYS.map(|w| (q, w)));
            lines.extend(turns.filter(|&(q, w)| (w.cross(joint.at - q) / w.length()).abs() < if pins.is_empty() { NEAR } else { ON_PAD }));
        }
        let mut places: Vec<Vec2> = Vec::new();
        if middles.is_empty() {
            let project = |&(q, w): &(Vec2, Vec2)| q + w.scaled((joint.at - q).dot(w) / w.dot(w));
            places.extend(lines.iter().map(project));
            for (i, a) in lines.iter().enumerate() {
                places.extend(lines[..i].iter().filter_map(|b| crossing(a.0, a.1, b.0, b.1)));
            }
            places.retain(|p| (*p - joint.at).length() < NEAR);
        } else {
            for m in &middles {
                places.push(m.closest(joint.at));
                places.extend(paths.iter().map(|p| m.closest(p[1])));
                for &(q, w) in &lines {
                    // Back and forth between both leads to where they meet.
                    let mut p = m.closest(joint.at);
                    for _ in 0..40 {
                        p = m.closest(q + w.scaled((p - q).dot(w) / w.dot(w)));
                    }
                    if (w.cross(p - q) / w.length()).abs() < 10.0 {
                        places.push(p);
                    }
                }
            }
            places.retain(|p| (*p - joint.at).length() < ON_PAD);
            places.retain(|p| pins.iter().all(|&(l, i)| self.task.pins[i as usize].on(l).is_some_and(|s| s.distance(*p, 1.0) == 0.0)));
        }
        places.iter_mut().for_each(|p| *p = p.round().vec());
        places.sort_by(|a, b| (a.x, a.y).partial_cmp(&(b.x, b.y)).unwrap());
        places.dedup();
        for &i in &joint.vias {
            self.vias[i].handle.take().into_iter().for_each(|h| self.world.remove(h));
        }
        let mut best: Option<(f64, Vec2, Vec<Vec<Vec2>>)> = None;
        for &to in &places {
            let limit = best.as_ref().map_or(old - WORTH, |b| b.0);
            let mut sum = 2.0 * off(to);
            let mut new = Vec::new();
            let fits = joint.vias.iter().all(|&i| {
                let v = &self.vias[i];
                self.world.fits(&crate::world::Piece { a: to, b: to, ..via_piece(self.task, v) })
            });
            if !fits {
                continue;
            }
            for (k, path) in paths.iter().enumerate() {
                let Some((cost, points)) = self.best_path(&self.strands[joint.ends[k].0], path, to, limit - sum) else { break };
                sum += cost;
                new.push(points);
            }
            if new.len() < paths.len() {
                continue;
            }
            if is_pair {
                sum += bend(to, &new[0], &new[1]);
            }
            if sum < limit {
                best = Some((sum, to, new));
            }
        }
        let found = best.is_some();
        if let Some((_, to, new)) = best {
            for (&(i, last), mut points) in joint.ends.iter().zip(new) {
                if last { points.reverse() }
                self.lift(i);
                self.strands[i].points = points;
                self.put(i);
            }
            joint.vias.iter().for_each(|&i| self.vias[i].at = to);
        }
        for &i in &joint.vias {
            self.vias[i].handle = Some(self.world.add(via_piece(self.task, &self.vias[i])));
        }
        found
    }

    /// The best way for a track whose first point moves, if it looks better than `limit`.
    fn best_path(&self, s: &Strand, path: &[Vec2], to: Vec2, limit: f64) -> Option<(f64, Vec<Vec2>)> {
        let mut ways: Vec<(f64, Vec<Vec2>, usize)> = Vec::new();
        for next in 1..path.len().min(5) {
            let q = path[next];
            for middle in [None, Some(elbows(to, q)[0]), Some(elbows(to, q)[1])] {
                let mut points = vec![to];
                points.extend(middle);
                points.extend_from_slice(&path[next..]);
                let points = straightened(points);
                if points.len() > 1 {
                    let cost = looks(&points, s.half);
                    if cost < limit {
                        ways.push((cost, points, path.len() - next));
                    }
                }
            }
        }
        ways.sort_by(|a, b| a.0.total_cmp(&b.0));
        ways.into_iter().find(|(_, p, same)| {
            // The rest is as it was.
            let new = p.len() - (same - 1).min(p.len() - 1);
            self.fits(s, &p[..(new + 1).min(p.len())])
        }).map(|w| (w.0, w.1))
    }

    /// Replaces parts of a track that do not look right.
    fn smooth(&mut self, i: usize) -> bool {
        let mut points = self.strands[i].points.clone();
        let mut changed = false;
        for _ in 0..20 {
            let Some(better) = self.smoother(&self.strands[i], &points) else { break };
            points = better;
            changed = true;
        }
        if changed {
            self.lift(i);
            self.strands[i].points = points;
            self.put(i);
        }
        changed
    }

    fn smoother(&self, s: &Strand, p: &[Vec2]) -> Option<Vec<Vec2>> {
        let old = looks(p, s.half);
        let mut ways: Vec<(f64, Vec<Vec2>, Vec<Vec2>)> = Vec::new();
        let last = p.len() - 1;
        let mut look = |from: usize, middle: &[Vec2], to: usize| {
            let mut part = vec![p[from]];
            part.extend_from_slice(middle);
            part.push(p[to]);
            let mut all = p[..from].to_vec();
            all.extend_from_slice(&part);
            all.extend_from_slice(&p[to + 1..]);
            let all = straightened(all);
            let cost = looks(&all, s.half);
            if cost < old - WORTH && all.len() > 1 {
                ways.push((cost, all, part));
            }
        };
        for k in (0..last).filter(|&k| is_flawed(p[k], p[k + 1])) {
            // Runs a neighbour along the line of the other one.
            for from in k.saturating_sub(3)..=k {
                for to in k + 1..=(k + 4).min(last) {
                    let (a, b) = (p[from], p[to]);
                    elbows(a, b).iter().for_each(|&e| look(from, &[e], to));
                    look(from, &[], to);
                    if to - from >= 3 {
                        let (d, e) = (p[from + 1] - a, p[to - 1] - b);
                        if let Some(x) = crossing(a, d, b, e).filter(|x| (*x - a).dot(d) > 0.0 && (*x - b).dot(e) > 0.0) {
                            look(from, &[x], to);
                        }
                    }
                    // The corner of a way with one elbow, spread to two places.
                    for e in elbows(a, b) {
                        for part in 1..8 {
                            let x = a + (e - a).scaled(part as f64 / 8.0);
                            look(from, &[x, x + (b - e)], to);
                        }
                    }
                }
            }
        }
        ways.sort_by(|a, b| a.0.total_cmp(&b.0));
        ways.into_iter().find(|w| self.fits(s, &w.2)).map(|w| w.1)
    }
}
