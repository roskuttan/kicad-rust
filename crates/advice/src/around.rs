//! What a track has around it: the planes that carry its current back.

use crate::picture::Picture;
use crate::run::{self, Run};
use crate::sheet::{Detour, Gap, between};

use ecad_geom::{MM, Nm, Pt, pt};
use ecad_signal::{Place, Stack};

/// A layer with ground or supply under or over most of a track.
#[derive(Clone, PartialEq, Debug)]
pub struct Plane {
    /// Its place in [`Picture::layers`].
    pub layer: usize,
    /// How far it is from the track, in millimetres.
    pub height: f64,
    pub gaps: Vec<Gap>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Around {
    pub layer: usize,
    pub front: Option<Plane>,
    pub back: Option<Plane>,
    /// How far ground on the track's own layer stays away from its edges, if that is near enough to
    /// matter.
    pub beside: Option<Nm>,
}

/// How much of a track has to have copper over or under it for that to be its plane.
const MOST: f64 = 0.5;

impl Around {
    pub fn of(picture: &Picture, stack: &Stack, run: &Run) -> Option<Around> {
        let layer = picture.place(run.layer)?;
        let plane = |l: usize| {
            let sheet = &picture.sheets[l];
            if sheet.is_empty() {
                return None;
            }
            let gaps = sheet.gaps(&run.points);
            let open: f64 = gaps.iter().map(Gap::length).sum();
            let height = stack.distance(run.layer, picture.layers[l])?;
            (open <= (1.0 - MOST) * run.length).then_some(Plane { layer: l, height, gaps })
        };
        let front = (0..layer).rev().find_map(plane);
        let back = (layer + 1..picture.layers.len()).find_map(plane);
        let mut around = Around { layer, front, back, beside: None };
        around.beside = around.ground_beside(picture, run);
        Some(around)
    }

    /// The nearest plane, which carries most of the current.
    pub fn main(&self) -> Option<&Plane> {
        self.planes().min_by(|a, b| a.height.total_cmp(&b.height))
    }

    pub fn planes(&self) -> impl Iterator<Item = &Plane> {
        self.front.iter().chain(&self.back)
    }

    pub fn place(&self, picture: &Picture) -> Place {
        let layer = |p: &Option<Plane>| p.as_ref().map(|p| picture.layers[p.layer]);
        Place {
            layer: picture.layers[self.layer],
            front: layer(&self.front),
            back: layer(&self.back),
            beside: self.beside,
        }
    }

    /// The usual distance to ground copper on the same layer, where there is some on both sides.
    fn ground_beside(&self, picture: &Picture, run: &Run) -> Option<Nm> {
        let height = self.main().map_or(1.5, |p| p.height);
        let reach = (3.0 * height).clamp(0.3, 3.0);
        let count = (run.length.ceil() as usize).clamp(3, 15);
        let mut found: Vec<Nm> = Vec::new();
        for i in 0..count {
            let at = (i as f64 + 0.5) / count as f64 * run.length;
            let sides = beside_at(picture, self.layer, run, at, reach);
            found.push(match sides {
                [Some(a), Some(b)] => a.max(b),
                _ => Nm::MAX,
            });
        }
        found.sort_unstable();
        let usual = found[count / 2];
        // In steps, so that calculations can be used again.
        (usual != Nm::MAX).then(|| (usual + 25_000) / 50_000 * 50_000).map(|d| d.max(50_000))
    }
}

/// The distances from the edges of a track to ground or supply on its own layer.
fn beside_at(picture: &Picture, layer: usize, run: &Run, at: f64, reach: f64) -> [Option<Nm>; 2] {
    let Some((p, along)) = at_place(&run.points, at) else { return [None; 2] };
    let half = f64::from(run.width) / 2.0;
    [1.0, -1.0].map(|side| {
        let off = |d: f64| {
            pt(
                (f64::from(p.x) - along.1 * side * d) as Nm,
                (f64::from(p.y) + along.0 * side * d) as Nm,
            )
        };
        let (near, far) = (off(half), off(half + reach * f64::from(MM)));
        let gaps = picture.sheets[layer].gaps(&[near, far]);
        match gaps.first() {
            None => Some(0),
            Some(g) if g.along.start > 0.0 => Some(0),
            Some(g) => g.entry.map(|_| (g.along.end * f64::from(MM)) as Nm),
        }
    })
}

/// How far aside ground still helps, in millimetres.
const ASIDE: f64 = 2.0;

/// Whether an area of ground or supply is over, under or beside a place of a track.
pub fn has_ground(picture: &Picture, layer: usize, run: &Run, at: f64) -> bool {
    let Some((p, along)) = at_place(&run.points, at) else { return true };
    let aside = |d: f64| {
        let d = d * f64::from(MM);
        pt(p.x - (along.1 * d) as Nm, p.y + (along.0 * d) as Nm)
    };
    let places = [p, aside(ASIDE), aside(-ASIDE)];
    let mut others = picture.sheets.iter().enumerate().filter(|(i, _)| *i != layer);
    others.any(|(_, s)| places.iter().any(|&p| s.net_at(p).is_some()))
        || beside_at(picture, layer, run, at, ASIDE).iter().any(Option::is_some)
}

/// A place on a path, some millimetres from its start, and the direction there.
pub fn at_place(points: &[Pt], at: f64) -> Option<(Pt, (f64, f64))> {
    let mut done = 0.0;
    let mut last = None;
    for w in points.windows(2) {
        let length = crate::mm(w[0], w[1]);
        if length == 0.0 {
            continue;
        }
        let t = ((at - done) / length).min(1.0);
        let scale = length * f64::from(MM);
        let along = (f64::from(w[1].x - w[0].x) / scale, f64::from(w[1].y - w[0].y) / scale);
        last = Some((between(w[0], w[1], t), along));
        done += length;
        if done >= at {
            break;
        }
    }
    last
}

/// A place where the current below a track has to leave it.
#[derive(Clone, PartialEq, Debug)]
pub struct Loss {
    pub gap: Gap,
    /// The layer with the gap.
    pub layer: usize,
    pub detour: Way,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Way {
    /// Around the end of the gap.
    Around(Detour),
    /// Through holes to another plane.
    Through { aside: f64, first: Pt, second: Pt },
    /// Through a capacitor, from one net to another.
    Cap { aside: f64, at: Pt },
    /// There is none.
    None,
}

impl Way {
    /// How far aside the current has to go, in millimetres.
    pub fn aside(&self) -> f64 {
        match self {
            Way::Around(d) => d.aside,
            Way::Through { aside, .. } | Way::Cap { aside, .. } => *aside,
            Way::None => FAR,
        }
    }
}

/// What counts as far for a current that finds no way at all, in millimetres.
const FAR: f64 = 30.0;

/// Finds where a run loses its plane and nothing else carries the current there.
pub fn losses(picture: &Picture, stack: &Stack, run: &Run, around: &Around) -> Vec<Loss> {
    let Some(main) = around.main() else { return Vec::new() };
    let other = around.planes().find(|p| p.layer != main.layer && p.height <= 3.0 * main.height);
    let mut out = Vec::new();
    for gap in &main.gaps {
        let (Some(exit), Some(entry)) = (&gap.exit, &gap.entry) else { continue };
        // The other plane takes over where it has copper.
        if let Some(other) = other
            && !other
                .gaps
                .iter()
                .any(|g| g.along.start < gap.along.end && gap.along.start < g.along.end)
        {
            continue;
        }
        if is_beside(picture, around, run, gap, main.height) {
            continue;
        }
        let mut detour =
            picture.sheets[main.layer].around(exit, entry).map_or(Way::None, Way::Around);
        let mut take = |way: Way| {
            if way.aside() < detour.aside() {
                detour = way;
            }
        };
        if exit.net == entry.net {
            for (l, sheet) in picture.sheets.iter().enumerate() {
                if l == main.layer || !picture.is_plane[l] {
                    continue;
                }
                let layers = (main.layer, l);
                let hole = |p: Pt| picture.hole(p, exit.net, layers, FAR);
                let (Some(a), Some(b)) = (hole(exit.at), hole(entry.at)) else { continue };
                // The other plane has to be whole between the two holes.
                if sheet.gaps(&[a.1.at, b.1.at]).iter().any(|g| g.length() > 2.0) {
                    continue;
                }
                let deep =
                    stack.distance(picture.layers[main.layer], picture.layers[l]).unwrap_or(0.0);
                let aside = (a.0 + b.0) / 2.0 + deep;
                take(Way::Through { aside, first: a.1.at, second: b.1.at });
            }
        } else {
            let middle = between(exit.at, entry.at, 0.5);
            if let Some((d, cap)) = picture.cap(middle, exit.net, entry.net, FAR) {
                take(Way::Cap { aside: d + 1.0, at: cap.at });
            }
        }
        out.push(Loss { gap: gap.clone(), layer: main.layer, detour });
    }
    out
}

/// Whether ground runs along a gap on the track's own layer, near enough to carry the current.
fn is_beside(picture: &Picture, around: &Around, run: &Run, gap: &Gap, height: f64) -> bool {
    let count = (gap.length() / 0.25).ceil().clamp(3.0, 60.0) as usize;
    let reach = (1.5 * height).clamp(0.3, 1.0);
    let good = (0..count).filter(|&i| {
        let at = gap.along.start + (i as f64 + 0.5) / count as f64 * gap.length();
        beside_at(picture, around.layer, run, at, reach).iter().any(Option::is_some)
    });
    good.count() * 10 >= count * 9
}

/// The parts of a run that cross a gap.
pub fn over(run: &Run, gap: &Gap) -> Vec<Pt> {
    run::part(&run.points, gap.along.start, gap.along.end)
}

/// The inductance that a detour adds, in nanohenries. After Johnson and Graham, High-Speed Digital
/// Design, 5.3: 5 nH per inch of slot times the logarithm of slot over track.
pub fn slot_inductance(aside: f64, width: f64) -> f64 {
    0.197 * aside * (aside / width).max(std::f64::consts::E).ln()
}

/// The part of a signal that a small inductance in its way throws back.
/// `ohms` is the impedance of the track and `edge` the time an edge takes, in picoseconds.
pub fn thrown_back(nanohenries: f64, ohms: f64, edge: f64) -> f64 {
    (nanohenries * 1000.0 / (2.0 * ohms * edge)).min(1.0)
}
