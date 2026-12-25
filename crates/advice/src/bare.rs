//! Fast signals with no ground near them.

use crate::around::{at_place, has_ground, thrown_back};
use crate::picture::Piece;
use crate::run::runs;
use crate::signal::{DELAY, OHMS};
use crate::text::number;
use crate::{Advisor, mm};

use ecad_board::{Board, Layer, LayerSet, NetId, Track, Zone};
use ecad_geom::{MM, Nm, Pt, Rect, pt};
use ecad_guide::{Basis, Fix, Level, Mark, Shape, Tip};
use ecad_intent::Bus;
use ecad_roles::NetKind;
use ecad_shape::Tree;

/// What a millimetre of track has in inductance if its current comes back some millimetres aside
/// and not right below, on top of what it has anyway. In nanohenries. Two tracks of 0.2 mm that are
/// 5 mm apart have 1.8, and one over ground on the other side of a board has 0.8.
const EXCESS: f64 = 1.0;
/// How far aside a ground track still helps, in millimetres.
const ASIDE: i32 = 2;
/// How finely tracks are looked at, in millimetres.
const STEP: f64 = 0.5;
/// Shorter stretches do not count. Around pins and capacitors ground is often left out on purpose,
/// because their pads are wide.
const LEAST: f64 = 5.0;
/// A layer has ground if more of the board than this is covered.
const FEW: f64 = 0.1;
/// How much of the bare places new ground has to reach.
const MOST: f64 = 0.8;
/// How wide the copper around a hole is, about.
const RING: Nm = 250_000;
/// Ground stays this far away from other copper, and needs some room itself.
const AROUND: Nm = 600_000;

/// A signal that lacks ground.
struct Bare {
    net: NetId,
    /// In millimetres.
    length: f64,
    /// The part of the signal that this throws back.
    part: f64,
    marks: Vec<Mark>,
}

fn bare_tip(title: String, length: f64, marks: Vec<Mark>) -> Tip {
    let says = format!(
        "For {} mm there is neither ground nor supply below or beside. The current has to come back a long way around there, and that loop works like an antenna. Stay over ground.",
        number(length, 0),
    );
    let tip = Tip::new("no-ground", Level::Advice, title).says(says);
    tip.basis(Basis::RuleOfThumb).lesson("return-path").marks(marks)
}

impl Advisor {
    /// About signals that have neither ground nor supply near them. Without any ground on the board
    /// there is a way to get it.
    pub(crate) fn bare(&self, board: &Board) -> Option<Tip> {
        let holds = |z: &&Zone| {
            z.keepout.is_none()
                && !(z.layers & LayerSet::ALL_COPPER).is_empty()
                && matches!(self.roles.kind(z.net), NetKind::Ground | NetKind::Supply)
        };
        // What an area covers is not known before it is filled.
        if board.zones.iter().filter(holds).any(|z| z.fills.is_empty()) {
            return None;
        }
        let has_areas = self.picture.sheets.iter().any(|s| !s.is_empty());
        let wires = self.ground_wires();
        let bare = |net: NetId| {
            let tracks = &self.picture.tracks[net.0 as usize];
            if !tracks.is_empty() || has_areas {
                return self.lacks_ground(net, tracks, &wires);
            }
            // As long as its track will be at least.
            let area = Rect::of(self.ends[net.0 as usize].iter().map(|e| e.at));
            self.suffers(net, mm(area.min, area.max), Vec::new())
        };
        let nets = (0..self.names.len() as u32).map(NetId);
        let mut all: Vec<Bare> = nets.filter_map(bare).collect();
        all.sort_by(|a, b| b.part.total_cmp(&a.part).then(a.net.0.cmp(&b.net.0)));
        let first = self.name(all.first()?.net);
        let title = match all.as_slice() {
            [_] => format!("{first} has no ground under it"),
            [_, second] => {
                format!("{first} and {} have no ground under them", self.name(second.net))
            }
            _ => format!("{first} and {} other fast signals have no ground", all.len() - 1),
        };
        let length = all[0].length;
        let marks: Vec<Mark> = all.into_iter().flat_map(|b| b.marks).collect();
        let edge = ecad_shape::closed::board_area(board, 5000).area;
        let few = FEW * edge.area().abs() / 1e12;
        if self.picture.sheets.iter().any(|s| s.area() > few) {
            return Some(bare_tip(title, length, marks));
        }
        let says = "The current of a fast signal comes back right below its track, if there is ground. Without it, the way back is long, and that loop works like an antenna.";
        let fix = self.cover(board, edge.bounds(), &marks);
        let tip = Tip::new("no-ground", Level::Advice, title).says(says).marks(marks);
        let tip = tip.basis(Basis::RuleOfThumb).lesson("ground-plane");
        Some(Tip { fix, ..tip })
    }

    /// About one net that is being drawn, if there is ground to stay over.
    pub(crate) fn bare_of(&self, net: NetId, tracks: &[Track]) -> Option<Tip> {
        if !self.picture.is_plane.contains(&true) {
            return None;
        }
        let bare = self.lacks_ground(net, tracks, &self.ground_wires())?;
        let title = format!("{} has no ground under it", self.name(net));
        Some(bare_tip(title, bare.length, bare.marks))
    }

    fn ground_wires(&self) -> Vec<Piece> {
        let nets = (0..self.names.len() as u32).map(NetId);
        let grounds = nets.filter(|&n| self.roles.kind(n) == NetKind::Ground);
        grounds.flat_map(|n| self.picture.pieces[n.0 as usize].iter().copied()).collect()
    }

    fn lacks_ground(&self, net: NetId, tracks: &[Track], wires: &[Piece]) -> Option<Bare> {
        if !self.may_suffer(net) {
            return None;
        }
        let reach = f64::from(ASIDE * MM);
        let beside = |at: Pt| wires.iter().any(|w| w.distance(at) < reach);
        let (mut length, mut marks) = (0.0, Vec::new());
        for run in runs(tracks) {
            let Some(layer) = self.picture.place(run.layer) else { continue };
            let count = (run.length / STEP).ceil().max(1.0) as usize;
            let step = run.length / count as f64;
            let mut stretches = vec![Vec::new()];
            for i in 0..count {
                let along = (i as f64 + 0.5) * step;
                let Some((at, _)) = at_place(&run.points, along) else { continue };
                if has_ground(&self.picture, layer, &run, along) || beside(at) {
                    stretches.push(Vec::new());
                } else if let Some(open) = stretches.last_mut() {
                    open.push(at);
                }
            }
            stretches.retain(|s| s.len() as f64 * step >= LEAST);
            length += stretches.iter().map(|s| s.len() as f64 * step).sum::<f64>();
            marks.extend(stretches.into_iter().map(|s| Mark::line(s).on(run.layer)));
        }
        self.suffers(net, length, marks)
    }

    /// Crystals and switching nodes are to be short, and the others are slow or not known.
    fn may_suffer(&self, net: NetId) -> bool {
        let bus = self.intent.net(net).bus;
        !matches!(bus, Bus::Slow | Bus::Unknown | Bus::Crystal | Bus::Switching)
    }

    /// Whether so many millimetres without ground do harm.
    fn suffers(&self, net: NetId, length: f64, marks: Vec<Mark>) -> Option<Bare> {
        if !self.may_suffer(net) {
            return None;
        }
        let it = self.intent.net(net);
        let edge = it.bus.needs().edge;
        let part = match it.partner {
            // The two currents of a pair mostly turn around into each other.
            Some(_) => 0.2 * (2.0 * length * DELAY / edge).min(1.0),
            None => thrown_back(EXCESS * length, OHMS, edge),
        };
        (part >= self.bearable(net)).then_some(Bare { net, length, part, marks })
    }

    /// Covers the layer with ground where that brings most of the bare places close to it.
    fn cover(&self, board: &Board, edge: Rect, bare: &[Mark]) -> Option<Fix> {
        let layers = &self.picture.layers;
        if edge.is_empty() || layers.len() < 2 {
            return None;
        }
        let grounds = (0..self.names.len() as u32).map(NetId);
        let grounds = grounds.filter(|&n| self.roles.kind(n) == NetKind::Ground);
        let ground = grounds.max_by_key(|n| (self.roles.nets[n.0 as usize].pads.len(), !n.0))?;
        let mut best: Option<(f64, f64, Layer)> = None;
        for (i, &layer) in layers.iter().enumerate() {
            if board.zones.iter().any(|z| z.keepout.is_none() && z.layers.contains(layer)) {
                continue;
            }
            let others = |p: &Piece| p.layer == i && p.net != ground;
            let pieces = self.picture.pieces.iter().flatten().copied();
            let pieces: Vec<Piece> = pieces.filter(others).collect();
            // A pad or via is a track that goes nowhere.
            let holes = self.picture.holes.all.iter().filter(|h| h.joins(i, i));
            let holes = holes.map(|h| {
                let width = h.drill + 2 * RING;
                Piece { net: h.net, layer: i, a: h.at, b: h.at, width }
            });
            let in_the_way: Vec<Piece> =
                pieces.iter().copied().chain(holes.filter(others)).collect();
            let covered = covered(&in_the_way, bare);
            let used = pieces.iter().map(|p| mm(p.a, p.b)).sum::<f64>();
            // With two the same, such as both inner ones of four, the first is near the parts.
            let is_better = |&(c, u, _): &(f64, f64, Layer)| (covered, -used) > (c, -u);
            if covered >= MOST && best.as_ref().is_none_or(is_better) {
                best = Some((covered, used, layer));
            }
        }
        let layer = best?.2;
        let (a, b) = (edge.min, edge.max);
        let corners = [a, pt(b.x, a.y), b, pt(a.x, b.y)];
        let corner = |p: &Pt| format!("(xy {} {})", f64::from(p.x) / 1e6, f64::from(p.y) / 1e6);
        let zone = format!(
            "(zone (net 0) (net_name \"\") (layer \"{}\") (hatch edge 0.5) (connect_pads (clearance 0.5)) \
             (min_thickness 0.25) (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon (pts {})))",
            layer.name(),
            corners.iter().map(corner).collect::<String>(),
        );
        let net = self.names[ground.0 as usize].clone();
        let label = format!("Cover {} with {}", layer.name(), self.name(ground));
        Some(Fix::board(&label, move |e| {
            let node = e.add(&zone)?;
            e.set_layer(node, layer)?;
            e.set_net(node, &net)
        }))
    }
}

/// The part of some places that has ground right there or a little aside if it flows around these
/// tracks.
fn covered(pieces: &[Piece], places: &[Mark]) -> f64 {
    let boxes: Vec<Rect> = pieces.iter().map(|p| Rect::of([p.a, p.b]).grown(p.width / 2)).collect();
    let tree = Tree::new(&boxes);
    let is_free = |at: Pt| {
        let mut free = true;
        tree.visit(&Rect::of([at]).grown(AROUND), |i| {
            let p = &pieces[i];
            free = p.distance(at) > f64::from(p.width / 2 + AROUND);
            free
        });
        free
    };
    let (mut all, mut good) = (0, 0);
    for mark in places {
        let Shape::Line(points) = &mark.shape else { continue };
        for w in points.windows(2) {
            let step = mm(w[0], w[1]).max(1e-3) * f64::from(MM);
            let aside = |d: f64| {
                let (x, y) = (f64::from(w[1].x - w[0].x) / step, f64::from(w[1].y - w[0].y) / step);
                pt(w[0].x - (y * d * 1e6) as i32, w[0].y + (x * d * 1e6) as i32)
            };
            all += 1;
            good += usize::from([0.0, 1.0, -1.0].iter().any(|&d| is_free(aside(d))));
        }
    }
    if all == 0 { 1.0 } else { f64::from(good as u32) / f64::from(all) }
}
