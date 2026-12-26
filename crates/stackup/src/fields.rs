//! Chips with a field of pins, and how many layers with tracks it takes to get all of them out.

use ecad_board::{Board, Footprint, NetId, PadKind};
use ecad_geom::Nm;
use ecad_roles::{NetKind, Part, Roles};
use std::collections::HashMap;

/// A chip whose pins lie in many rows below it.
#[derive(Clone, PartialEq, Debug)]
pub struct Field {
    pub reference: String,
    pub pads: usize,
    /// From one pin to the next.
    pub pitch: Nm,
    /// How many layers with tracks its signals need to get out.
    pub layers: usize,
    /// There is no room for a track between two vias, so vias have to go into the pads.
    pub is_tight: bool,
}

/// The least sizes for fine boards that all makers offer without asking for more money.
const TRACK: Nm = 100_000;
const GAP: Nm = 100_000;
const VIA: Nm = 400_000;
/// And what many of them do on request.
const FINE: (Nm, Nm) = (90_000, 350_000);
/// Fewer rows than this come out from the outside alone.
const ROWS: usize = 5;
/// How much of the room between the vias can be used in practice.
const USED: f64 = 0.8;

/// All chips with a field of pins, the one that needs the most layers first.
pub fn fields(board: &Board, roles: &Roles) -> Vec<Field> {
    let parts = board.footprints.iter().zip(&roles.parts);
    let mut out: Vec<Field> = parts.filter_map(|(f, p)| field(f, p, roles)).collect();
    out.sort_by_key(|f| std::cmp::Reverse((f.layers, f.pads)));
    out
}

fn field(footprint: &Footprint, part: &Part, roles: &Roles) -> Option<Field> {
    let pads = footprint.pads.iter().zip(&part.pads);
    let flat = pads.filter(|(p, _)| p.kind == PadKind::Smd && !p.number.is_empty());
    let pads: Vec<_> = flat.collect();
    if pads.len() < ROWS * ROWS {
        return None;
    }
    let pitch = pitch(&pads.iter().map(|(_, p)| (p.at.x, p.at.y)).collect::<Vec<_>>())?;
    let least = |of: fn(&ecad_geom::Pt) -> Nm| pads.iter().map(|(_, p)| of(&p.at)).min();
    let (left, top) = (least(|p| p.x)?, least(|p| p.y)?);
    let step = |v: Nm| ((v as f64) / pitch as f64).round() as usize;
    let places: Vec<(usize, usize, NetId)> =
        pads.iter().map(|(_, p)| (step(p.at.x - left), step(p.at.y - top), p.net)).collect();
    let columns = places.iter().map(|p| p.0).max()? + 1;
    let rows = places.iter().map(|p| p.1).max()? + 1;
    // A row around a large pad in the middle is no field.
    if columns.min(rows) < ROWS || 5 * pads.len() < 2 * columns * rows {
        return None;
    }
    let depth = |p: &(usize, usize, NetId)| {
        p.0.min(p.1).min(columns - 1 - p.0).min(rows - 1 - p.1)
    };
    let mut deep = vec![0_usize; columns.min(rows).div_ceil(2)];
    let is_signal = |net: NetId| net != NetId::NONE && roles.kind(net) == NetKind::Signal;
    for p in places.iter().filter(|p| is_signal(p.2)) {
        deep[depth(p)] += 1;
    }

    let size = pads.iter().map(|(p, _)| p.stack.on(footprint.side).size);
    let size = size.map(|s| s.x.min(s.y)).max()?;
    let between = |obstacle: Nm, track: Nm, gap: Nm| {
        ((pitch - obstacle - gap).max(0) / (track + gap)) as usize
    };
    let mut inner = between(VIA, TRACK, GAP);
    let mut outer = between(size, TRACK, GAP);
    if inner == 0 {
        inner = between(FINE.1, FINE.0, FINE.0);
        outer = outer.max(between(size, FINE.0, FINE.0));
    }
    // Ways out of the rows inside of a ring, which lead between the pins of that ring.
    let ways = |ring: usize, tracks: usize| {
        let around = 2 * (columns - 2 * ring) + 2 * (rows - 2 * ring);
        USED * (around.saturating_sub(4) * tracks) as f64
    };
    let total = |from: usize| deep.iter().skip(from).sum::<usize>() as f64;
    // The outermost row leaves on the side of the chip, and as much of the next as fits.
    let first = total(1).min(ways(0, outer)).min(deep.get(1).copied().unwrap_or(0) as f64);
    let is_tight = inner == 0;
    let most = (1..deep.len()).map(|ring| {
        let left = if ring == 1 { total(1) - first } else { total(ring) };
        left / ways(ring - 1, inner.max(1)).max(1.0)
    });
    let most = most.fold(0.0, f64::max);
    let more = most.ceil() as usize;
    Some(Field { reference: part.reference.clone(), pads: pads.len(), pitch, layers: 1 + more, is_tight })
}

/// The usual distance to the nearest neighbour.
fn pitch(at: &[(Nm, Nm)]) -> Option<Nm> {
    let mut count: HashMap<Nm, usize> = HashMap::new();
    for a in at {
        let apart = |b: &&(Nm, Nm)| (a.0 - b.0).abs().max((a.1 - b.1).abs());
        let near = at.iter().filter(|b| *b != a).map(|b| apart(&b)).min()?;
        // Rounded to 10 µm.
        *count.entry((near + 5_000) / 10_000 * 10_000).or_default() += 1;
    }
    let most = count.into_iter().max_by_key(|(pitch, n)| (*n, -pitch))?;
    Some(most.0).filter(|p| *p >= 200_000)
}
