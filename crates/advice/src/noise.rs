//! What tracks with quick voltages do to weak signals beside them.
//!
//! Two tracks side by side are the plates of a capacitor. When one of them jumps, the other jumps
//! along, by as much as that capacitor is large compared with all that holds the quiet track in
//! its place. That matters for signals that nothing drives strongly: those of crystals, and those
//! by which a regulator sees what it gives.

use crate::Advisor;
use crate::around::{Around, at_place};
use crate::impedance::snap;
use crate::picture::{Piece, pieces};
use crate::run::{Run, runs};
use crate::text::{number, size};
use ecad_board::{NetId, Track};
use ecad_geom::{MM, Nm, Pt, Rect};
use ecad_guide::{Basis, Level, Mark, Tip};
use ecad_intent::Bus;
use ecad_roles::{BondKind, Kind, NetKind};
use ecad_shape::Tree;
use ecad_signal::Place;
use std::collections::{BTreeMap, HashMap};

/// From here on noise is told, in volts. A regulator looks at 0.6 to 1.2 V, a crystal makes about
/// 1 V, so this is some hundredths of either.
const NOISE: f64 = 0.05;
/// How often a track is asked what is beside it, in millimetres.
const STEP: f64 = 0.25;
/// What is farther away than this does not count.
const REACH: Nm = 2 * MM;
/// What a pin of a chip and other pads hold, in picofarads.
const PIN: f64 = 5.0;
const PAD: f64 = 0.5;
/// By how much fast signals jump, in volts.
const LOGIC: f64 = 3.3;

/// Tracks whose voltage jumps, with how far it does.
#[derive(Default)]
pub struct Loud {
    pieces: Vec<(Piece, f64)>,
    tree: Tree,
}

impl Loud {
    fn new(pieces: Vec<(Piece, f64)>) -> Loud {
        let boxes: Vec<Rect> = pieces.iter().map(|p| Rect::of([p.0.a, p.0.b])).collect();
        Loud { tree: Tree::new(&boxes), pieces }
    }
}

/// What one net does to a quiet one.
struct Noise {
    from: NetId,
    /// How far it jumps, in volts.
    jump: f64,
    /// Between the two, in picofarads.
    capacitance: f64,
    /// For how long they are side by side, in millimetres.
    length: f64,
    /// The places on the quiet track.
    marks: BTreeMap<usize, Vec<Pt>>,
    /// The least gap between them, in nanometres.
    gap: f64,
    /// The width of both, and what is around them.
    widths: (Nm, Nm),
    place: Place,
}

impl Advisor {
    /// Tips about all weak signals.
    pub(crate) fn weak_signals(&self) -> Vec<Tip> {
        let loud = self.loud();
        let quiet = (0..self.names.len() as u32).map(NetId).filter(|&n| self.is_weak(n));
        quiet.filter_map(|n| self.disturbed(n, &self.picture.tracks[n.0 as usize], loud)).collect()
    }

    /// Tips for tracks of a net that are just being drawn.
    pub(crate) fn noise_of(&self, net: NetId, drawn: &[Track]) -> Vec<Tip> {
        if self.is_weak(net) {
            let tracks = &self.picture.tracks[net.0 as usize];
            let all: Vec<Track> = tracks.iter().chain(drawn).cloned().collect();
            return self.disturbed(net, &all, self.loud()).into_iter().collect();
        }
        let Some(jump) = self.jump(net) else { return Vec::new() };
        let own = pieces(drawn, &self.picture.layers);
        let around = Rect::of(own.iter().flat_map(|p| [p.a, p.b])).grown(REACH);
        let loud = Loud::new(own.into_iter().map(|p| (p, jump)).collect());
        let is_near = |n: &NetId| {
            let mut pieces = self.picture.pieces[n.0 as usize].iter();
            pieces.any(|p| Rect::of([p.a, p.b]).touches(&around))
        };
        let quiet = (0..self.names.len() as u32).map(NetId);
        let quiet = quiet.filter(|&n| self.is_weak(n)).filter(is_near);
        quiet.filter_map(|n| self.disturbed(n, &self.picture.tracks[n.0 as usize], &loud)).collect()
    }

    fn loud(&self) -> &Loud {
        self.loud.get_or_init(|| {
            let nets = (0..self.names.len() as u32).map(NetId);
            let jumps = nets.filter_map(|n| Some((n, self.jump(n)?)));
            let of = |(n, jump): (NetId, f64)| {
                self.picture.pieces[n.0 as usize].iter().map(move |p| (*p, jump))
            };
            Loud::new(jumps.flat_map(of).collect())
        })
    }

    /// Whether hardly anything holds the voltage of a net.
    fn is_weak(&self, net: NetId) -> bool {
        self.intent.net(net).bus == Bus::Crystal
            || self.roles.bonds.iter().any(|b| {
                b.kind == BondKind::Sensitive
                    && self.roles.pad(b.to).net == net
                    && self.roles.part(b.to).kind == Kind::Regulator
            })
    }

    /// By how much a net jumps, if it does so quickly. The two halves of a pair cancel out.
    fn jump(&self, net: NetId) -> Option<f64> {
        let it = self.intent.net(net);
        match it.bus {
            Bus::Switching => {
                // As far as the highest supply of its regulator.
                let parts =
                    self.roles.nets[net.0 as usize].pads.iter().map(|&r| self.roles.part(r));
                let nets = parts.filter(|p| p.kind == Kind::Regulator).flat_map(|p| &p.pads);
                let volts = nets.filter_map(|p| self.intent.nets.get(p.net.0 as usize)?.volts);
                Some(volts.fold(5.0, f64::max))
            }
            bus if bus.is_fast() && it.partner.is_none() => Some(LOGIC),
            _ => None,
        }
    }

    fn disturbed(&self, net: NetId, tracks: &[Track], loud: &Loud) -> Option<Tip> {
        let mut found: HashMap<NetId, Noise> = HashMap::new();
        let mut holds = 0.0;
        for (number, run) in runs(tracks).iter().enumerate() {
            holds += self.beside(net, number, run, loud, &mut found).unwrap_or(0.0);
        }
        if found.is_empty() {
            return None;
        }
        for &r in &self.roles.nets[net.0 as usize].pads {
            let part = self.roles.part(r);
            holds += match part.kind {
                Kind::Capacitor => part.value.map_or(10.0, |farads| farads * 1e12),
                kind if kind.is_chip() => PIN,
                _ => PAD,
            };
        }
        let volts = |n: &Noise| n.jump * n.capacitance / (holds + n.capacitance);
        let worst = found
            .into_values()
            .max_by(|a, b| volts(a).total_cmp(&volts(b)).then(b.from.0.cmp(&a.from.0)))?;
        let noise = volts(&worst);
        if noise < NOISE {
            return None;
        }
        let [weak, from] = [net, worst.from].map(|n| self.name(n));
        let why = match self.intent.net(net).bus {
            Bus::Crystal => "The signal of a crystal is weak",
            _ => "A regulator goes by this voltage",
        };
        let advice = match self.gap_for(&worst, 0.8 * NOISE / noise) {
            Some(gap) => format!("Keep {} between them, or ground.", size(gap)),
            None => "Put ground between them, or lead one of them another way.".to_owned(),
        };
        let says = format!(
            "They are side by side for {} mm, so each time {from} jumps, {weak} jumps by about {} V. {why}. {advice}",
            number(worst.length, 0),
            number(noise, 2),
        );
        let layers = runs(tracks);
        let marks = worst.marks.into_iter().filter_map(|(number, points)| {
            let (a, b) = (*points.first()?, *points.last()?);
            Some(Mark::line(vec![a, b]).on(layers.get(number)?.layer))
        });
        let tip = Tip::new("noise", Level::Advice, format!("{weak} runs beside {from}"));
        Some(tip.says(says).basis(Basis::Calculated).lesson("noise").marks(marks.collect()))
    }

    /// From the first track to the one at a place in `sizes`, or to ground, in picofarads for each
    /// millimetre.
    fn capacitance(&self, place: &Place, sizes: &[Nm], to: usize) -> Option<f64> {
        let sizes: Vec<Nm> = sizes.iter().map(|&s| snap(s, 1.12)).collect();
        // From farads per metre.
        Some(self.lines.per_metre(place, &sizes)?.capacitance[0][to].abs() * 1e9)
    }

    /// The gap that lets only this part of the noise through.
    fn gap_for(&self, noise: &Noise, part: f64) -> Option<Nm> {
        let (a, b) = noise.widths;
        let at = |gap: Nm| self.capacitance(&noise.place, &[a, gap, b], 1);
        let now = at(noise.gap as Nm)?;
        let gaps = [3, 5, 8, 10, 15, 20].map(|tenths| tenths * (MM / 10));
        gaps.into_iter().find(|&gap| at(gap).is_some_and(|c| c <= now * part))
    }

    /// Adds up what is beside one path of a quiet net. Gives what holds the path itself in place, in
    /// picofarads.
    fn beside(
        &self,
        net: NetId,
        number: usize,
        run: &Run,
        loud: &Loud,
        found: &mut HashMap<NetId, Noise>,
    ) -> Option<f64> {
        let around = Around::of(&self.picture, &self.lines.stack, run)?;
        let place = around.place(&self.picture);
        let between = |sizes: &[Nm], i: usize| self.capacitance(&place, sizes, i);
        let count = (run.length / STEP).ceil().max(1.0) as usize;
        let step = run.length / count as f64;
        for i in 0..count {
            let Some((at, _)) = at_place(&run.points, (i as f64 + 0.5) * step) else { continue };
            let mut near: HashMap<NetId, (f64, usize)> = HashMap::new();
            loud.tree.visit(&Rect::of([at]).grown(REACH), |j| {
                let (p, _) = &loud.pieces[j];
                let gap = p.distance(at) - f64::from(p.width + run.width) / 2.0;
                if p.layer == around.layer && p.net != net && gap < f64::from(REACH) {
                    let nearest = near.entry(p.net).or_insert((gap, j));
                    if gap < nearest.0 {
                        *nearest = (gap, j);
                    }
                }
                true
            });
            for (from, (gap, j)) in near {
                let (p, jump) = &loud.pieces[j];
                // Ground between the two keeps them apart.
                let middle = crate::sheet::between(at, p.nearest(at), 0.5);
                let sheet = &self.picture.sheets[around.layer];
                let is_ground = |n: NetId| self.roles.kind(n) == NetKind::Ground;
                if gap < 1.0 || sheet.net_at(middle).is_some_and(is_ground) {
                    continue;
                }
                let Some(each) = between(&[run.width, gap as Nm, p.width], 1) else { continue };
                let noise = found.entry(from).or_insert_with(|| Noise {
                    from,
                    jump: *jump,
                    capacitance: 0.0,
                    length: 0.0,
                    marks: BTreeMap::new(),
                    gap,
                    widths: (run.width, p.width),
                    place,
                });
                noise.capacitance += each * step;
                noise.length += step;
                noise.gap = noise.gap.min(gap);
                noise.marks.entry(number).or_default().push(at);
            }
        }
        Some(between(&[run.width], 0)? * run.length)
    }
}
