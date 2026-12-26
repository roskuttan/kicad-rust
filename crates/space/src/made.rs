//! Bodies for parts that have no model, made from what the footprint draws: the outline of the
//! part, its pads and their holes.
//!
//! How high a part is, and what colour, is not in a footprint. The most similar part of the same
//! library that has a model tells it.

use crate::flat;
use crate::parts::{reach, room};
use ecad_board::{Footprint, Geometry, Layer, PadKind, PadShape};
use ecad_casing::{Casing, Footing, Land, Placed, recognize};
use ecad_geom::Pt;
use ecad_solid::{Material, Piece, Solid};
use std::collections::{HashMap, HashSet};
use std::f32::consts::TAU;
use std::sync::{Mutex, OnceLock};

type P2 = [f32; 2];

/// What a footprint tells of the part, as seen from above it, in millimetres.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Plan {
    library: String,
    name: String,
    /// Around the body, to the left. Never empty.
    outline: Vec<P2>,
    leads: Vec<Lead>,
    /// Where the first pin is, if there are enough to mix them up.
    first: Option<P2>,
    height: Option<f32>,
    thickness: f32,
    /// The true dimensions, if the footprint has them or it is a part that is known, and what is
    /// printed on it.
    casing: Option<(Placed, String)>,
}

#[derive(Clone, PartialEq, Debug)]
struct Lead {
    at: P2,
    /// From the middle to the edge, along its two directions.
    half: [P2; 2],
    is_round: bool,
    /// The smaller side of the hole. Pads without one lie on the board.
    hole: Option<f32>,
}

const METAL: [f32; 3] = [0.824, 0.820, 0.781];
const BLACK: [f32; 3] = [0.148, 0.145, 0.145];

/// Libraries of things that are only on the board and never fitted.
const NO_PARTS: [&str; 10] = [
    "Symbol",
    "MountingHole",
    "TestPoint",
    "Jumper",
    "NetTie",
    "Fiducial",
    "Panelization",
    "Calibration_Scale",
    "Connector_PCBEdge",
    "RF_Antenna",
];

fn add(a: P2, b: P2) -> P2 {
    [a[0] + b[0], a[1] + b[1]]
}

fn sub(a: P2, b: P2) -> P2 {
    [a[0] - b[0], a[1] - b[1]]
}

fn times(a: P2, by: f32) -> P2 {
    [a[0] * by, a[1] * by]
}

fn dot(a: P2, b: P2) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}

fn length(a: P2) -> f32 {
    dot(a, a).sqrt()
}

fn unit(a: P2) -> P2 {
    times(a, 1.0 / length(a).max(1e-9))
}

fn area(outline: &[P2]) -> f32 {
    let next = outline.iter().cycle().skip(1);
    outline.iter().zip(next).map(|(a, b)| a[0] * b[1] - a[1] * b[0]).sum::<f32>() / 2.0
}

fn holds(outline: &[P2], p: P2) -> bool {
    let next = outline.iter().cycle().skip(1);
    let crossed = outline.iter().zip(next).filter(|(a, b)| {
        (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
    });
    crossed.count() % 2 == 1
}

/// The place on the outline that is nearest.
fn nearest(outline: &[P2], p: P2) -> P2 {
    let next = outline.iter().cycle().skip(1);
    let on = outline.iter().zip(next).map(|(a, b)| {
        let d = sub(*b, *a);
        let t = (dot(sub(p, *a), d) / dot(d, d).max(1e-12)).clamp(0.0, 1.0);
        add(*a, times(d, t))
    });
    let far = |q: &P2| length(sub(*q, p));
    on.min_by(|a, b| far(a).total_cmp(&far(b))).unwrap_or(p)
}

fn bounds(points: &[P2]) -> [P2; 2] {
    let (mut low, mut high) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for p in points {
        for i in 0..2 {
            low[i] = low[i].min(p[i]);
            high[i] = high[i].max(p[i]);
        }
    }
    [low, high]
}

/// The smallest outline without dents around all points.
fn hull(mut points: Vec<P2>) -> Vec<P2> {
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    points.dedup();
    let half = |points: &mut dyn Iterator<Item = P2>| {
        let mut out: Vec<P2> = Vec::new();
        for p in points {
            while let [.., a, b] = out[..]
                && dot(sub(b, a), [p[1] - a[1], a[0] - p[0]]) <= 1e-6
            {
                out.pop();
            }
            out.push(p);
        }
        out.pop();
        out
    };
    let mut out = half(&mut points.iter().copied());
    out.extend(half(&mut points.iter().rev().copied()));
    out
}

/// The outline of the part in these drawings. Some of them have details, or gaps where pads are.
fn body(shapes: Vec<Vec<P2>>) -> Option<Vec<P2>> {
    let hull = hull(shapes.iter().flatten().copied().collect());
    let best = largest_loop(shapes).filter(|l| area(l) > 0.6 * area(&hull)).unwrap_or(hull);
    (best.len() > 2 && area(&best) > 0.01).then_some(best)
}

/// The largest closed line among the drawings.
fn largest_loop(shapes: Vec<Vec<P2>>) -> Option<Vec<P2>> {
    let key = |p: P2| p.map(|c| (c * 100.0).round() as i32);
    let is_closed = |l: &[P2]| l.len() > 2 && key(l[0]) == key(l[l.len() - 1]);
    let (closed, mut open): (Vec<_>, Vec<_>) = shapes.into_iter().partition(|l| is_closed(l));
    let mut all: Vec<Vec<P2>> = closed;
    while let Some(mut line) = open.pop() {
        while !is_closed(&line) {
            let end = key(line[line.len() - 1]);
            let next = open.iter().position(|l| key(l[0]) == end || key(l[l.len() - 1]) == end);
            let Some(next) = next else { break };
            let mut next = open.swap_remove(next);
            if key(next[0]) != end {
                next.reverse();
            }
            line.extend(&next[1..]);
        }
        if is_closed(&line) {
            all.push(line);
        }
    }
    let mut best = all.into_iter().max_by(|a, b| area(a).abs().total_cmp(&area(b).abs()))?;
    best.pop();
    best.dedup_by_key(|p| key(*p));
    if area(&best) < 0.0 {
        best.reverse();
    }
    Some(best)
}

fn circle(at: P2, radius: f32, steps: usize) -> Vec<P2> {
    let on = |i| {
        let (sin, cos) = (i as f32 / steps as f32 * TAU).sin_cos();
        [at[0] + radius * cos, at[1] + radius * sin]
    };
    (0..steps).map(on).collect()
}

/// What is printed on the part: what the footprint says, or its value.
fn marking(f: &Footprint) -> String {
    let own = f.field("Marking").or_else(|| f.field("Value")).unwrap_or("");
    own.replace("\\n", "\n").lines().take(4).map(str::trim).collect::<Vec<_>>().join("\n")
}

impl Plan {
    /// `None` for footprints that stand for no part.
    pub fn new(f: &Footprint, thickness: f32) -> Option<Plan> {
        let (library, name) = f.lib_id.split_once(':').unwrap_or(("", &f.lib_id));
        let is_none = NO_PARTS.contains(&library)
            || f.has_attribute("board_only")
            || f.has_attribute("exclude_from_pos_files") && f.has_attribute("exclude_from_bom");
        if is_none || f.pads.is_empty() || is_bare(f, name) {
            return None;
        }
        let is_front = f.side != Layer::B_CU;
        let local = |p: Pt| -> P2 {
            let [x, y] = flat(f.transform.invert(p), Pt::default());
            if is_front { [x, y] } else { [x, -y] }
        };
        let fab = if is_front { Layer::F_FAB } else { Layer::B_FAB };
        let lines = f.shapes.iter().filter(|s| s.layers.contains(fab)).filter_map(|s| {
            let points: Vec<Pt> = match &s.geometry {
                Geometry::Line(a, b) => vec![*a, *b],
                Geometry::Circle { center, radius } => {
                    let around = circle(local(*center), *radius as f32 * 1e-6, 48);
                    return Some(around.iter().chain(&around[..1]).copied().collect());
                }
                Geometry::Rect { angle, .. } if angle.0 == 0.0 => {
                    let r = reach(&s.geometry);
                    let (a, b) = (r.min, r.max);
                    vec![a, Pt { x: b.x, y: a.y }, b, Pt { x: a.x, y: b.y }, a]
                }
                Geometry::Arc(a) => a.points(20_000.0),
                Geometry::Polygon(c) => {
                    let points = c.points();
                    points.iter().chain(points.first()).copied().collect()
                }
                _ => return None,
            };
            (points.len() > 1).then(|| points.into_iter().map(local).collect::<Vec<P2>>())
        });
        let outline = body(lines.collect()).unwrap_or_else(|| {
            let r = room(f, Default::default());
            let ([a, b, _], [c, d, _]) = (r.min, r.max);
            vec![[a, b], [c, b], [c, d], [a, d]]
        });
        let mut leads = Vec::new();
        let mut first = None;
        for p in &f.pads {
            let copper = p.stack.on(f.side);
            let on_side = p.layers.contains(f.side);
            if p.kind == PadKind::Mechanical || !on_side && p.drill.is_none() {
                continue;
            }
            // Small holes only lead heat away.
            let hole = p.drill.as_ref().map(|d| d.size.x.min(d.size.y) as f32 * 1e-6);
            if hole.is_some_and(|h| h < 0.45) {
                continue;
            }
            let at = local(p.position);
            let along = |x: f64, y: f64| {
                let v = ecad_geom::Vec2::new(x / 2.0, y / 2.0).rotated(p.angle);
                sub(local((p.position.vec() + v).round()), at)
            };
            let half = [along(copper.size.x as f64, 0.0), along(0.0, copper.size.y as f64)];
            if matches!(p.number.as_str(), "1" | "A1") {
                first = first.or(Some(at));
            }
            let is_round = matches!(copper.shape, PadShape::Circle);
            leads.push(Lead { at, half, is_round, hole });
        }
        if leads.is_empty() {
            return None;
        }
        let height = f.field("Height").and_then(millimetres).or_else(|| height_in(name));
        let casing = f.field(ecad_casing::FIELD).and_then(|t| t.parse().ok());
        let casing = casing.map(|c| Placed { casing: c, at: [0.0; 2], turns: 0, is_sure: true });
        let casing = casing.or_else(|| {
            let land = |l: &Lead| {
                let [a, b] = l.half;
                let half = [a[0].abs().max(b[0].abs()), a[1].abs().max(b[1].abs())];
                Land { at: l.at, half, hole: l.hole }
            };
            let pads: Vec<Land> = leads.iter().map(land).collect();
            let names = [name, f.field("Value").unwrap_or(""), f.field("Marking").unwrap_or("")];
            let mut found =
                recognize(&Footing { names: &names, body: bounds(&outline), pads: &pads, first })?;
            // What a person wrote down counts more than what is usual.
            if let Some(height) = height {
                let own = found.casing.clone().with_height(height);
                (found.casing, found.is_sure) = (own.unwrap_or(found.casing), true);
            }
            Some(found)
        });
        Some(Plan {
            library: library.to_owned(),
            name: name.to_owned(),
            outline,
            first: first.filter(|_| leads.len() > 2),
            leads,
            height,
            thickness,
            casing: casing.map(|c| (c, marking(f))),
        })
    }

    /// Nothing says how high the body is, so its width has to tell.
    pub fn is_guess(&self) -> bool {
        match &self.casing {
            Some((placed, _)) => !placed.is_sure,
            None => self.height.is_none() && kin(&self.library, &self.name).is_none(),
        }
    }

    /// Whether the body shows more than the models of KiCad's library do, which leave out what is
    /// printed on modules, or their antennas.
    pub fn is_better(&self) -> bool {
        let is_radio = |p: &Placed| p.is_sure && matches!(p.casing, Casing::Radio(_));
        self.casing.as_ref().is_some_and(|(p, _)| is_radio(p))
    }

    /// The same for footprints that would get the same body, however they are turned.
    pub fn key(&self) -> String {
        let r = |p: P2| p.map(|c| (c * 50.0).round() as i32);
        let leads = self.leads.iter().map(|l| (r(l.at), l.hole.map(|h| (h * 50.0) as i32)));
        let half = self.leads.iter().map(|l| l.half.map(|h| r([length(h), 0.0])[0]));
        format!(
            "{}:{} {:?} {:?} {:?} {:?} {} {:?}",
            self.library,
            self.name,
            self.outline.iter().map(|p| r(*p)).collect::<Vec<_>>(),
            leads.collect::<Vec<_>>(),
            half.collect::<Vec<_>>(),
            self.height,
            self.thickness,
            self.casing
        )
    }

    pub fn solid(&self) -> Solid {
        if let Some((casing, marking)) = &self.casing {
            // Pads are turned by quarters, or the part does not fit them anyway.
            let pads = self.leads.iter().filter(|l| l.hole.is_none()).map(|l| {
                let [a, b] = l.half;
                [l.at, [a[0].abs() + b[0].abs(), a[1].abs() + b[1].abs()]]
            });
            let marking: Vec<&str> = marking.lines().collect();
            return casing.solid(&marking, &pads.collect::<Vec<_>>());
        }
        let kin = kin(&self.library, &self.name);
        let [low, high] = bounds(&self.outline);
        let side = (high[0] - low[0]).min(high[1] - low[1]);
        let height = self.height.or(kin.map(|k| k.height));
        let height = height.unwrap_or((0.4 * side).clamp(0.3, 8.0)).max(0.1);
        let body = kin.map_or(Material::of(BLACK, 1.0), |k| k.material);
        let mut out = Builder::default();
        let metal = Material::of(METAL, 1.0);

        let inside: Vec<bool> = self.leads.iter().map(|l| holds(&self.outline, l.at)).collect();
        let lying = |i: usize| self.leads[i].hole.is_none();
        let count = self.leads.len();
        let is_grid =
            count >= 4 && (0..count).all(|i| lying(i) && inside[i] && self.leads[i].is_round);
        let is_chip = count == 2 && (0..2).all(lying) && is_chip(&self.name);
        let thin = (0.12 * height).clamp(0.02, 0.2);
        let bottom = if is_grid {
            let size = self.leads.iter().map(|l| length(l.half[0])).fold(0.0, f32::max);
            (size * 1.3).min(height * 0.4)
        } else if (0..count).any(|i| lying(i) && !inside[i]) {
            (0.06 * height).min(0.15)
        } else {
            0.01
        };

        if is_chip {
            let across = unit(sub(self.leads[1].at, self.leads[0].at));
            let far = |p: &P2| dot(*p, across);
            let from = self.outline.iter().map(far).fold(f32::INFINITY, f32::min);
            let to = self.outline.iter().map(far).fold(f32::NEG_INFINITY, f32::max);
            let end = 0.2 * (to - from);
            let middle =
                clip(&clip(&self.outline, across, from + end), times(across, -1.0), end - to);
            out.prism(&middle, 0.02 * height, 0.98 * height, body);
            out.prism(&clip(&self.outline, times(across, -1.0), -(from + end)), 0.0, height, metal);
            out.prism(&clip(&self.outline, across, to - end), 0.0, height, metal);
            return out.done();
        }

        out.prism(&self.outline, bottom, height, body);
        for (lead, inside) in self.leads.iter().zip(inside) {
            let edge = nearest(&self.outline, lead.at);
            if let Some(hole) = lead.hole {
                let r = (0.36 * hole).min(0.8);
                let tip = -self.thickness - (1.5f32).min(0.5 + hole);
                let pin = circle(lead.at, r, 12);
                if inside || length(sub(edge, lead.at)) < r {
                    out.prism(&pin, tip, bottom + 0.05, metal);
                } else {
                    // A wire that comes out at the side and bends down.
                    let up = (0.5 * height).max(r);
                    out.prism(&pin, tip, up + r, metal);
                    out.strip(lead.at, edge, 0.0, 1.8 * r, [up - r, up + r], metal);
                }
            } else if is_grid {
                out.ball(lead.at, 1.05 * length(lead.half[0]), bottom, metal);
            } else if inside {
                let [a, b] = lead.half;
                let corners = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]]
                    .map(|[s, t]| add(lead.at, add(times(a, s * 0.97), times(b, t * 0.97))));
                // Not beyond the body, where only solder is.
                let inner = overlap(&corners, &self.outline);
                out.prism(&inner, 0.0, bottom + thin, metal);
            } else {
                let toward = unit(sub(edge, lead.at));
                let [a, b] = lead.half;
                let (long, wide) = if dot(a, toward).abs() > dot(b, toward).abs() {
                    (length(a), length(b))
                } else {
                    (length(b), length(a))
                };
                let gap = length(sub(edge, lead.at));
                // The foot ends a little before the pad does.
                let foot = (long * 0.55).min(gap - thin).max(0.0);
                let out_to = sub(lead.at, times(toward, long * 0.55));
                let bend = add(lead.at, times(toward, foot * 0.4));
                let wide = 2.0 * wide * if wide < 0.5 { 0.62 } else { 0.85 };
                let up = (0.5 * height).max(bottom + thin);
                out.strip(out_to, bend, 0.0, wide, [0.0, thin], metal);
                out.strip(bend, add(bend, times(toward, thin)), 0.0, wide, [0.0, up], metal);
                out.strip(bend, edge, 0.02, wide, [up - thin, up], metal);
            }
        }
        if let Some(first) = self.first.filter(|_| side > 0.8 && body.color[0] < 0.4) {
            let middle = times(add(low, high), 0.5);
            let edge =
                if holds(&self.outline, first) { first } else { nearest(&self.outline, first) };
            let r = (0.06 * side).clamp(0.08, 0.5);
            // In from the edge, also when the pin is there.
            let keep = |i: usize| edge[i].clamp(low[i] + 2.4 * r, high[i] - 2.4 * r);
            let at = [keep(0), keep(1)];
            if holds(&self.outline, at) && length(sub(at, middle)) > r {
                let mark = Material::of([0.45, 0.45, 0.45], 1.0);
                out.prism(&circle(at, r, 24), height, height + 0.01, mark);
            }
        }
        out.done()
    }
}

/// Contacts of the board itself, which springs or clips touch later: nobody buys a part for them,
/// and nothing is soldered there.
fn is_bare(f: &Footprint, name: &str) -> bool {
    let is_lying = f.pads.iter().all(|p| p.drill.is_none() && p.kind != PadKind::ThroughHole);
    if !f.has_attribute("exclude_from_bom") || !is_lying {
        return false;
    }
    let paste = if f.side == Layer::B_CU { Layer::B_PASTE } else { Layer::F_PASTE };
    let words = [name, f.field("Value").unwrap_or(""), f.field("Description").unwrap_or("")];
    let words = words.join(" ").to_lowercase().replace(['_', '-'], " ");
    let says = ["pogo", "test pad", "testpad", "test point", "testpoint", "contact pad", "bare pad"];
    f.pads.iter().all(|p| !p.layers.contains(paste)) || says.iter().any(|w| words.contains(w))
}

/// Parts whose contacts are caps at their ends, such as `R_0603_1608Metric`.
fn is_chip(name: &str) -> bool {
    let mut words = name.split('_');
    let kind = words.next().unwrap_or("");
    let size = words.next().unwrap_or("");
    ["R", "C", "L", "LED", "D", "Fuse"].contains(&kind)
        && size.len() >= 4
        && size.bytes().all(|b| b.is_ascii_digit())
}

/// What is on the far side of a line: where `dot(p, way) >= from`.
fn clip(outline: &[P2], way: P2, from: f32) -> Vec<P2> {
    let mut out = Vec::new();
    let next = outline.iter().cycle().skip(1);
    for (a, b) in outline.iter().zip(next) {
        let (u, v) = (dot(*a, way) - from, dot(*b, way) - from);
        if u >= 0.0 {
            out.push(*a);
        }
        if (u > 0.0 && v < 0.0) || (u < 0.0 && v > 0.0) {
            out.push(add(*a, times(sub(*b, *a), u / (u - v))));
        }
    }
    out
}

/// What of `outline` is in a box around `other`.
fn overlap(outline: &[P2], other: &[P2]) -> Vec<P2> {
    let [low, high] = bounds(other);
    let mut out = clip(outline, [1.0, 0.0], low[0]);
    out = clip(&out, [-1.0, 0.0], -high[0]);
    out = clip(&out, [0.0, 1.0], low[1]);
    clip(&out, [0.0, -1.0], -high[1])
}

/// Names of KiCad's library often tell the height, such as `_H5.4mm`.
fn height_in(name: &str) -> Option<f32> {
    let has = |c: char| name.split('_').any(|w| w.strip_prefix(c).and_then(millimetres).is_some());
    if has('W') && !has('L') {
        // Here it is the other side of the part, as seen from above.
        return None;
    }
    name.split('_').filter_map(|w| millimetres(w.strip_prefix('H')?)).next()
}

pub(crate) fn millimetres(text: &str) -> Option<f32> {
    let number = text.trim().strip_suffix("mm")?.trim().parse::<f32>().ok()?;
    (number > 0.05 && number < 200.0).then_some(number)
}

/// What the name of a part tells, such as `SOIC-8_3.9x4.9mm_P1.27mm`.
struct Traits<'a> {
    name: &'a str,
    /// `SOIC`.
    word: &'a str,
    /// Width, length and the distance between pins.
    sizes: [Option<f32>; 3],
}

impl Traits<'_> {
    fn of(name: &str) -> Traits<'_> {
        let word = name.split(['-', '_']).next().unwrap_or("");
        let number = |t: &str| t.trim_end_matches("mm").parse::<f32>().ok().filter(|n| *n > 0.0);
        let words = || name.split('_');
        let body = words().find_map(|w| {
            let mut parts = w.split('x');
            // Not those that count pins, such as `1x04`.
            let (a, b) = (parts.next()?, parts.next()?);
            let is_size = w.contains('.') || w.ends_with("mm");
            Some((number(a).filter(|_| is_size)?, number(b)?))
        });
        let pitch = words().find_map(|w| number(w.strip_prefix('P')?));
        Traits { name, word, sizes: [body.map(|b| b.0), body.map(|b| b.1), pitch] }
    }

    fn far_from(&self, other: &Traits) -> f32 {
        let pairs = self.name.bytes().zip(other.name.bytes());
        let same = pairs.take_while(|(a, b)| a.eq_ignore_ascii_case(b)).count();
        let mut far = 1.0 - same as f32 / self.name.len().max(1) as f32;
        far += if self.word.eq_ignore_ascii_case(other.word) { 0.0 } else { 1.0 };
        // Words such as `Vertical` and `Socket`.
        let words = |name: &'_ str| -> HashSet<String> {
            let all = name.split(['_', '-']).filter(|w| !w.contains(|c: char| c.is_ascii_digit()));
            all.map(str::to_ascii_lowercase).collect()
        };
        let (own, others) = (words(self.name), words(other.name));
        let all = own.union(&others).count().max(1) as f32;
        far += 1.5 * (1.0 - own.intersection(&others).count() as f32 / all);
        for (i, pair) in self.sizes.iter().zip(other.sizes).enumerate() {
            let weight = [1.5, 0.3, 0.7][i];
            far += weight
                * match pair {
                    (Some(a), Some(b)) => (a / b).ln().abs().min(1.5),
                    (None, None) => 0.0,
                    _ => 0.5,
                };
        }
        far
    }
}

#[derive(Clone, Copy, Debug)]
struct Kin {
    height: f32,
    material: Material,
}

/// What the most similar parts of the library are like, of those that have a model.
fn kin(library: &str, name: &str) -> Option<Kin> {
    let folder = format!("{library}.3dshapes/");
    let own = Traits::of(name);
    let all = ecad_models::built_in().names().enumerate();
    let all = all.filter_map(|(i, n)| Some((i, n.strip_prefix(folder.as_str())?)));
    let all = all.filter(|(_, n)| *n != name);
    let mut all: Vec<(f32, usize)> = all.map(|(i, n)| (own.far_from(&Traits::of(n)), i)).collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Some models have a wrong height, so the middle one of three counts.
    let near: Vec<Kin> = all.iter().filter_map(|(_, i)| of_model(*i)).take(3).collect();
    let first = near.first()?;
    let mut heights: Vec<f32> = near.iter().map(|k| k.height).collect();
    heights.sort_by(f32::total_cmp);
    let height = if heights.len() == 3 { heights[1] } else { first.height };
    Some(Kin { height, material: first.material })
}

fn of_model(model: usize) -> Option<Kin> {
    static KNOWN: OnceLock<Mutex<HashMap<usize, Option<Kin>>>> = OnceLock::new();
    let known = KNOWN.get_or_init(Default::default);
    if let Some(kin) = known.lock().ok()?.get(&model) {
        return *kin;
    }
    let solid = ecad_models::built_in().read(model).ok();
    let kin = solid.as_ref().and_then(|s| {
        let height = s.bounds()?[1][2];
        // The body is what takes the most room, and is not metal if there is anything else.
        let size = |p: &Piece| {
            let [low, high] = Solid { pieces: vec![p.clone()], ..Solid::default() }.bounds()?;
            Some((0..3).map(|i| high[i] - low[i]).product::<f32>())
        };
        let rank = |p: &Piece| (!p.material.metal, size(p).unwrap_or(0.0));
        let body = s.pieces.iter().max_by(|a, b| {
            let (a, b) = (rank(a), rank(b));
            a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
        })?;
        (height > 0.05).then_some(Kin { height, material: body.material })
    });
    known.lock().ok()?.insert(model, kin);
    kin
}

#[derive(Default)]
struct Builder {
    pieces: Vec<Piece>,
}

impl Builder {
    fn piece(&mut self, material: Material) -> &mut Piece {
        let i = self.pieces.iter().position(|p| p.material == material).unwrap_or_else(|| {
            self.pieces.push(Piece { material, ..Piece::default() });
            self.pieces.len() - 1
        });
        &mut self.pieces[i]
    }

    fn prism(&mut self, outline: &[P2], low: f32, high: f32, material: Material) {
        if outline.len() < 3 || high <= low {
            return;
        }
        let mut outline = outline.to_vec();
        if area(&outline) < 0.0 {
            outline.reverse();
        }
        let piece = self.piece(material);
        let n = outline.len();
        let normal = |i: usize| {
            let d = unit(sub(outline[(i + 1) % n], outline[i]));
            [d[1], -d[0]]
        };
        for i in 0..n {
            let own = normal(i);
            // Many short lines stand for a curve.
            let with = |other: P2| if dot(own, other) > 0.8 { unit(add(own, other)) } else { own };
            let ends = [
                (outline[i], with(normal((i + n - 1) % n))),
                (outline[(i + 1) % n], with(normal((i + 1) % n))),
            ];
            let first = piece.points.len() as u32;
            for (p, normal) in ends {
                for z in [low, high] {
                    piece.points.push([p[0], p[1], z]);
                    piece.normals.push([normal[0], normal[1], 0.0]);
                }
            }
            piece.triangles.push([first, first + 2, first + 3]);
            piece.triangles.push([first, first + 3, first + 1]);
        }
        let mut face: Vec<u32> = Vec::new();
        earcut::Earcut::new().earcut(outline.iter().copied(), &[], &mut face);
        for (z, up) in [(low, -1.0), (high, 1.0)] {
            let first = piece.points.len() as u32;
            piece.points.extend(outline.iter().map(|p| [p[0], p[1], z]));
            piece.normals.extend(outline.iter().map(|_| [0.0, 0.0, up]));
            for t in face.chunks_exact(3) {
                let [a, b, c] = [t[0], t[1], t[2]].map(|i| outline[i as usize]);
                let is_left = dot(sub(b, a), [c[1] - a[1], a[0] - c[0]]) > 0.0;
                let t = [t[0] + first, t[1] + first, t[2] + first];
                piece.triangles.push(if is_left == (up > 0.0) { t } else { [t[0], t[2], t[1]] });
            }
        }
    }

    /// A straight bar from one place to another and a little further.
    fn strip(&mut self, a: P2, b: P2, more: f32, wide: f32, z: [f32; 2], material: Material) {
        let along = unit(sub(b, a));
        let b = add(b, times(along, more));
        let aside = times([-along[1], along[0]], wide / 2.0);
        if length(sub(b, a)) > 1e-3 {
            let outline = [sub(a, aside), sub(b, aside), add(b, aside), add(a, aside)];
            self.prism(&outline, z[0], z[1], material);
        }
    }

    /// Pressed flat between the board and the part.
    fn ball(&mut self, at: P2, radius: f32, height: f32, material: Material) {
        const AROUND: u32 = 14;
        const UP: u32 = 7;
        let piece = self.piece(material);
        let first = piece.points.len() as u32;
        for i in 0..=UP {
            let (sin, cos) = (i as f32 / UP as f32 * TAU / 2.0).sin_cos();
            for j in 0..AROUND {
                let (y, x) = (j as f32 / AROUND as f32 * TAU).sin_cos();
                let z = height / 2.0 * (1.0 - cos);
                piece.points.push([at[0] + radius * sin * x, at[1] + radius * sin * y, z]);
                piece.normals.push([sin * x, sin * y, -cos]);
            }
        }
        for i in 0..UP {
            for j in 0..AROUND {
                let corner = |i, j| first + i * AROUND + j % AROUND;
                let [a, b, c, d] =
                    [corner(i, j), corner(i, j + 1), corner(i + 1, j + 1), corner(i + 1, j)];
                piece.triangles.push([a, b, c]);
                piece.triangles.push([a, c, d]);
            }
        }
    }

    fn done(self) -> Solid {
        Solid { pieces: self.pieces, warnings: Vec::new() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_board::Board;

    fn body_of(library: &str, name: &str) -> Solid {
        plan_of(library, name).solid()
    }

    fn plan_of(library: &str, name: &str) -> Plan {
        let pack = ecad_library::pack::built_in();
        let library = pack.footprints.iter().find(|l| l.name == library).unwrap();
        let text = pack.text(library.find(name).unwrap()).unwrap();
        let rest = text.split_once("(layer").unwrap().1;
        let board = Board::parse(format!(
            "(kicad_pcb (version 20240108) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal)) \
             (footprint \"{}:{name}\" (at 0 0) (layer{rest})",
            library.name
        ));
        Plan::new(&board.unwrap().footprints[0], 1.6).unwrap()
    }

    /// Each edge is used once in each direction, and the volume is positive: nothing is open or
    /// inside out.
    fn is_whole(solid: &Solid) -> bool {
        solid.pieces.iter().all(|piece| {
            let key = |i: u32| piece.points[i as usize].map(|c| (c * 1e4).round() as i32);
            let mut edges: HashMap<_, i32> = HashMap::new();
            let mut volume = 0.0;
            for t in &piece.triangles {
                let [a, b, c] = t.map(|i| piece.points[i as usize]);
                volume += a[0] * (b[1] * c[2] - b[2] * c[1])
                    + a[1] * (b[2] * c[0] - b[0] * c[2])
                    + a[2] * (b[0] * c[1] - b[1] * c[0]);
                for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    *edges.entry((key(a), key(b))).or_default() += 1;
                    *edges.entry((key(b), key(a))).or_default() -= 1;
                }
            }
            volume > 0.0 && edges.values().all(|n| *n == 0)
        })
    }

    #[test]
    fn bare_contacts_have_no_body() {
        let plan = |attributes: &str, layers: &str, name: &str| {
            let pads: String = (0..4)
                .map(|i| format!("(pad \"{i}\" smd circle (at {i} 0) (size 0.8 0.8) (layers {layers}))"))
                .collect();
            let board = Board::parse(format!(
                "(kicad_pcb (version 20240108) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal)) \
                 (footprint \"own:{name}\" (at 0 0) (layer \"F.Cu\") (attr {attributes}) {pads}))"
            ));
            Plan::new(&board.unwrap().footprints[0], 1.6).is_some()
        };
        let (soldered, bare) = ("\"F.Cu\" \"F.Mask\" \"F.Paste\"", "\"F.Cu\" \"F.Mask\"");
        assert!(plan("smd", soldered, "Thing") && plan("smd", bare, "Thing"));
        assert!(plan("smd exclude_from_bom", soldered, "Thing"));
        assert!(!plan("smd exclude_from_bom", bare, "Thing"));
        assert!(!plan("smd exclude_from_bom", soldered, "Pogo_1x04"));
    }

    /// Packages with a usual name get their true leads, also when no model has these sizes.
    #[test]
    fn known_packages_have_true_leads() {
        for (library, name, size) in [
            ("Package_SO", "SOIC-8-1EP_3.9x4.9mm_P1.27mm_EP2.41x3.3mm", [6.0, 4.9, 1.75]),
            ("Package_SO", "TSSOP-20_4.4x6.5mm_P0.65mm", [6.4, 6.5, 1.2]),
            ("Package_QFP", "LQFP-64_10x10mm_P0.5mm", [12.0, 12.0, 1.6]),
            ("Package_TO_SOT_SMD", "SOT-23-5", [2.8, 2.9, 1.45]),
            ("Package_DFN_QFN", "QFN-32-1EP_5x5mm_P0.5mm_EP3.45x3.45mm", [5.0, 5.0, 0.9]),
        ] {
            let plan = plan_of(library, name);
            assert!(plan.casing.is_some() && !plan.is_guess(), "{name}");
            let [low, high] = plan.casing.unwrap().0.casing.solid(&[]).bounds().unwrap();
            for i in 0..3 {
                let own = high[i] - low[i];
                assert!((own - size[i]).abs() < 0.25, "{name}: {own} for {}", size[i]);
            }
        }
    }

    #[test]
    fn bodies_fit_their_footprints() {
        for (library, name, size) in [
            ("Package_SO", "SOIC-8_3.9x4.9mm_P1.27mm", [6.0, 4.9]),
            ("Package_QFP", "LQFP-64_10x10mm_P0.5mm", [12.0, 12.0]),
            ("Package_DIP", "DIP-14_W7.62mm", [8.2, 19.05]),
            ("Resistor_SMD", "R_0603_1608Metric", [1.6, 0.8]),
            ("Capacitor_THT", "CP_Radial_D10.0mm_P5.00mm", [10.0, 10.0]),
            ("Inductor_SMD", "L_12x12mm_H8mm", [12.4, 12.4]),
            ("Package_DFN_QFN", "QFN-32-1EP_5x5mm_P0.5mm_EP3.45x3.45mm", [5.0, 5.0]),
        ] {
            let solid = Plan { casing: None, ..plan_of(library, name) }.solid();
            assert!(is_whole(&solid), "{name}");
            let [low, high] = solid.bounds().unwrap();
            for i in 0..2 {
                let own = high[i] - low[i];
                assert!((own / size[i] - 1.0).abs() < 0.08, "{name}: {own} for {}", size[i]);
            }
            assert!(high[2] > 0.2 && high[2] < 25.0, "{name}: {}", high[2]);
        }
    }

    #[test]
    fn names_tell_the_height() {
        assert_eq!(height_in("CP_Radial_D10.0mm_H12.5mm_P5.00mm"), Some(12.5));
        assert_eq!(height_in("HC49_Vertical"), None);
        assert_eq!(height_in("Resonator-2Pin_W6.0mm_H3.0mm"), None);
        assert_eq!(millimetres("0mm"), None);
        assert!(is_chip("LED_0603_1608Metric") && !is_chip("CP_Elec_6.3x7.7"));
    }
}
